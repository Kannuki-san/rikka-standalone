use rikka_format::truncate;
use rikka_llm::Effort;
use rikka_llm_accounts::ConnectedModel;

use crate::thread::Thread;
use crate::turn::Speaker;

pub(crate) const LONGEST: usize = 60;

const INSTRUCTION: &str = include_str!("../../../prompts/title.md");
const EXCERPT: usize = 2_000;
const ROOM: u32 = 2_000;
const QUOTES: [char; 8] = ['"', '\'', '“', '”', '「', '」', '『', '』'];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TitledBy {
    #[default]
    FirstWords,
    Model,
    Person,
}

impl TitledBy {
    pub(crate) fn is_first_words(&self) -> bool {
        *self == TitledBy::FirstWords
    }
}

/// The first question and answer of a thread, from which a model titles it.
#[derive(Clone, Debug)]
pub struct Opening {
    said: String,
}

impl Opening {
    /// The opening of `thread` once it was answered, until the person says more or it is titled.
    #[must_use]
    pub fn of(thread: &Thread) -> Option<Opening> {
        if !thread.titled_by().is_first_words() {
            return None;
        }
        let turns = thread.turns();
        let mut asked = turns.iter().filter(|turn| turn.speaker() == Speaker::User);
        let question = asked.next()?;
        if asked.next().is_some() {
            return None;
        }
        let answer = turns
            .iter()
            .rev()
            .find(|turn| turn.speaker() == Speaker::Model)?;
        Some(Opening {
            said: format!(
                "<person>\n{}\n</person>\n\n<answer>\n{}\n</answer>",
                truncate(question.body().text().trim(), EXCERPT),
                truncate(answer.body().text().trim(), EXCERPT),
            ),
        })
    }

    pub async fn title(self, hired: &ConnectedModel) -> rikka_llm::Result<Option<String>> {
        let effort = hired
            .info()
            .and_then(|info| info.nearest_effort(Effort::Off));
        let mut request = hired
            .model()
            .chat()
            .system(INSTRUCTION.trim())
            .user(self.said)
            .max_tokens(ROOM);
        if let Some(effort) = effort {
            request = request.effort(effort);
        }
        Ok(cleaned(&request.send().await?.text()))
    }
}

fn cleaned(title: &str) -> Option<String> {
    let line = title.lines().map(str::trim).find(|line| !line.is_empty())?;
    let bare = line
        .trim_start_matches('#')
        .trim()
        .trim_matches(QUOTES)
        .trim();
    (!bare.is_empty()).then(|| truncate(bare, LONGEST).into_owned())
}
