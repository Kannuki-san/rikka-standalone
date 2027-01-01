use serde_json::{Value, json};

use crate::cloud_code::signature::Signature;
use crate::content::Content;
use crate::random;
use crate::reasoning::Reasoning;
use crate::tool_use::ToolUse;
use crate::transport::text_of;
use crate::vendor::Vendor;

#[derive(Debug)]
pub(super) enum Part {
    Thought {
        text: String,
        signature: Option<String>,
    },
    Text {
        text: String,
        signature: Option<String>,
    },
    Call {
        call: ToolUse,
        signature: Option<String>,
    },
}

impl Part {
    pub(super) fn read(part: &Value) -> Option<Part> {
        let signature = filled(text_of(part, "thoughtSignature"));
        if let Some(call) = part.get("functionCall") {
            let id = filled(text_of(call, "id")).unwrap_or_else(random::call_id);
            let input = call.get("args").cloned().unwrap_or_else(|| json!({}));
            return Some(Part::Call {
                call: ToolUse::new(id, text_of(call, "name"), input),
                signature,
            });
        }

        let text = text_of(part, "text").to_owned();
        if text.is_empty() && signature.is_none() {
            return None;
        }
        Some(
            match part.get("thought").and_then(Value::as_bool) == Some(true) {
                true => Part::Thought { text, signature },
                false => Part::Text { text, signature },
            },
        )
    }

    pub(super) fn join(&mut self, next: Part) -> Option<Part> {
        match (self, next) {
            (
                Part::Text { text, signature },
                Part::Text {
                    text: more,
                    signature: newer,
                },
            ) => {
                text.push_str(&more);
                if newer.is_some() {
                    *signature = newer;
                }
                None
            }
            (
                Part::Thought {
                    text,
                    signature: signature @ None,
                },
                Part::Thought {
                    text: more,
                    signature: newer,
                },
            ) => {
                text.push_str(&more);
                *signature = newer;
                None
            }
            (_, next) => Some(next),
        }
    }

    pub(super) fn into_content(self) -> Vec<Content> {
        let (signature, content) = match self {
            Part::Thought {
                text,
                signature: Some(signature),
            } => {
                let part = json!({
                    "text": text,
                    "thought": true,
                    "thoughtSignature": signature,
                });
                let thought = Reasoning::opaque(Vendor::Antigravity, text, part);
                (None, Some(Content::Reasoning(thought)))
            }
            Part::Thought {
                text,
                signature: None,
            } => (None, Some(Content::Reasoning(Reasoning::new(text)))),
            Part::Text { text, signature } => (
                signature.map(|signature| Signature::Text { signature }),
                (!text.is_empty()).then(|| Content::text(text)),
            ),
            Part::Call { call, signature } => (
                signature.map(|signature| Signature::Call {
                    id: call.id().to_owned(),
                    signature,
                }),
                Some(Content::ToolUse(call)),
            ),
        };
        signature
            .map(Content::from)
            .into_iter()
            .chain(content)
            .collect()
    }
}

fn filled(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}
