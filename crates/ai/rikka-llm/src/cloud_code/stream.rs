use serde_json::Value;

use crate::assembler::Assemble;
use crate::cloud_code::decode::{self, Finish};
use crate::cloud_code::part::Part;
use crate::error::{Error, Result};
use crate::event::Event;
use crate::failure;
use crate::response::Response;
use crate::transport::text_of;
use rikka_tool::Usage;

#[derive(Debug, Default)]
pub(super) struct Assembler {
    started: bool,
    id: String,
    model: String,
    parts: Vec<Part>,
    calls: usize,
    usage: Usage,
    earlier_legs: Usage,
    continued: bool,
    ended: Option<String>,
}

impl Assemble for Assembler {
    fn feed(&mut self, data: &str) -> Result<Vec<Event>> {
        let frame: Value =
            serde_json::from_str(data).map_err(|error| Error::Malformed(error.to_string()))?;
        let answer = decode::answer(&frame);
        if let Some(error) = failure::streamed(&frame).or_else(|| failure::streamed(answer)) {
            return Err(error);
        }
        if let Some(reason) = decode::blocked(answer) {
            return Err(Error::Declined(reason.to_owned()));
        }

        let mut events = self.start(answer);
        let candidate = decode::candidate(answer);
        if candidate.is_some() && std::mem::take(&mut self.continued) {
            self.leg_ended();
        }
        if let Some(usage) = answer.get("usageMetadata") {
            self.usage = decode::usage(usage);
        }
        let Some(candidate) = candidate else {
            return Ok(events);
        };
        for part in decode::parts(candidate).iter().filter_map(Part::read) {
            events.extend(self.take(part));
        }
        match decode::finish(candidate) {
            Some(Finish::Continued { .. }) => self.continued = true,
            Some(Finish::Ended { reason }) => self.ended = Some(reason.to_owned()),
            None => {}
        }
        Ok(events)
    }

    fn finish(&mut self) -> Result<Vec<Event>> {
        let Some(reason) = self.ended.take() else {
            return Err(Error::broken_off());
        };
        let content = std::mem::take(&mut self.parts)
            .into_iter()
            .flat_map(Part::into_content)
            .collect();

        Ok(vec![Event::Done(Box::new(Response::new(
            std::mem::take(&mut self.id),
            std::mem::take(&mut self.model),
            content,
            decode::stop(&reason, self.calls > 0),
            Usage {
                output: self.earlier_legs.output + self.usage.output,
                reasoning: self.earlier_legs.reasoning + self.usage.reasoning,
                ..self.usage
            },
        )))])
    }
}

impl Assembler {
    fn start(&mut self, answer: &Value) -> Vec<Event> {
        if self.started {
            return Vec::new();
        }
        self.started = true;
        text_of(answer, "responseId").clone_into(&mut self.id);
        text_of(answer, "modelVersion").clone_into(&mut self.model);
        vec![Event::Start {
            id: self.id.clone(),
            model: self.model.clone(),
        }]
    }

    fn leg_ended(&mut self) {
        self.earlier_legs.output += std::mem::take(&mut self.usage.output);
        self.earlier_legs.reasoning += std::mem::take(&mut self.usage.reasoning);
    }

    fn take(&mut self, part: Part) -> Vec<Event> {
        let events = match &part {
            Part::Thought { text, .. } | Part::Text { text, .. } if text.is_empty() => Vec::new(),
            Part::Thought { text, .. } => vec![Event::Reasoning(text.clone())],
            Part::Text { text, .. } => vec![Event::Text(text.clone())],
            Part::Call { call, .. } => {
                let index = self.calls;
                self.calls += 1;
                vec![
                    Event::ToolStart {
                        index,
                        id: call.id().to_owned(),
                        name: call.name().to_owned(),
                    },
                    Event::ToolInput {
                        index,
                        delta: call.input().to_string(),
                    },
                    Event::ToolCall(call.clone()),
                ]
            }
        };

        let apart = match self.parts.last_mut() {
            Some(last) => last.join(part),
            None => Some(part),
        };
        self.parts.extend(apart);
        events
    }
}
