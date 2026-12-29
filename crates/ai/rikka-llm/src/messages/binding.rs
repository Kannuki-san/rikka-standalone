use std::collections::HashSet;
use std::sync::LazyLock;

use rikka_net::StatusCode;
use rikka_sync::Mutex;
use serde_json::{Value, json};

use crate::failure::Failure;
use crate::messages::thread::Key;

pub(super) const BETA: &str = "thinking-binding-controls-2026-08-01";

const MISMATCH: &str = "block is bound to a different conversation";

static RELAXED: LazyLock<Mutex<HashSet<Key>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Binding {
    Checked,
    Relaxed,
}

impl Binding {
    pub(super) fn of(conversation: Option<&Key>) -> Binding {
        match conversation.is_some_and(|key| RELAXED.lock().contains(key)) {
            true => Binding::Relaxed,
            false => Binding::Checked,
        }
    }

    pub(super) fn relax(conversation: Option<&Key>) -> Binding {
        if let Some(key) = conversation {
            RELAXED.lock().insert(key.clone());
        }
        Binding::Relaxed
    }

    pub(super) fn apply(self, head: &mut Value) -> Thinking {
        if self == Binding::Checked {
            return Thinking::Sent;
        }
        match head["thinking"]["type"].as_str() {
            None | Some("adaptive") => {
                head["thinking"]["type"] = json!("adaptive");
                head["thinking"]["block_binding"] =
                    json!({ "prefix_mismatch_behavior": "drop_block" });
                Thinking::Sent
            }
            Some(_) => Thinking::LeftOut,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Thinking {
    Sent,
    LeftOut,
}

impl Thinking {
    pub(super) fn trim(self, mut turn: Value) -> Option<Value> {
        if self == Thinking::LeftOut
            && let Some(blocks) = turn["content"].as_array_mut()
        {
            blocks.retain(|block| {
                !matches!(
                    block["type"].as_str(),
                    Some("thinking" | "redacted_thinking")
                )
            });
            if blocks.is_empty() {
                return None;
            }
        }
        Some(turn)
    }
}

pub(super) fn is_mismatch(failure: &Failure) -> bool {
    failure.refusal().is_some_and(|refusal| {
        refusal.status == StatusCode::BAD_REQUEST && refusal.message.contains(MISMATCH)
    })
}
