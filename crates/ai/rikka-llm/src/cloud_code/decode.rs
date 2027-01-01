use serde_json::Value;

use crate::stop::Stop;
use crate::transport::{count_of, text_of};
use rikka_tool::Usage;

pub(super) const CONTINUATION_TOKEN: &str = "continuationToken";
const CONTINUATION: &str = "CONTINUATION";
const UNSPECIFIED: &str = "FINISH_REASON_UNSPECIFIED";

#[derive(Debug)]
pub(super) enum Finish<'a> {
    Continued { token: &'a str },
    Ended { reason: &'a str },
}

pub(super) fn answer(frame: &Value) -> &Value {
    frame.get("response").unwrap_or(frame)
}

pub(super) fn candidate(answer: &Value) -> Option<&Value> {
    answer.get("candidates")?.as_array()?.first()
}

pub(super) fn parts(candidate: &Value) -> &[Value] {
    candidate
        .pointer("/content/parts")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

pub(super) fn finish(candidate: &Value) -> Option<Finish<'_>> {
    match text_of(candidate, "finishReason") {
        "" | UNSPECIFIED => None,
        CONTINUATION => match text_of(candidate, CONTINUATION_TOKEN) {
            "" => None,
            token => Some(Finish::Continued { token }),
        },
        reason => Some(Finish::Ended { reason }),
    }
}

pub(super) fn stop(reason: &str, wants_tools: bool) -> Stop {
    match reason {
        "MAX_TOKENS" => Stop::MaxTokens,
        "SAFETY" | "RECITATION" | "LANGUAGE" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII" => {
            Stop::Filtered
        }
        "MALFORMED_FUNCTION_CALL" | "UNEXPECTED_TOOL_CALL" => {
            Stop::Declined("the model asked for a tool it could not spell".to_owned())
        }
        _ if wants_tools => Stop::ToolUse,
        _ => Stop::End,
    }
}

pub(super) fn blocked(answer: &Value) -> Option<&str> {
    answer
        .pointer("/promptFeedback/blockReason")
        .and_then(Value::as_str)
        .filter(|reason| !reason.is_empty())
}

pub(super) fn usage(usage: &Value) -> Usage {
    let reasoning = count_of(usage, "thoughtsTokenCount");
    Usage {
        reasoning,
        ..Usage::of_prompt(
            count_of(usage, "promptTokenCount"),
            count_of(usage, "candidatesTokenCount") + reasoning,
            count_of(usage, "cachedContentTokenCount"),
            0,
        )
    }
}
