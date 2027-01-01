use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::content::Content;
use crate::reasoning::Reasoning;
use crate::vendor::Vendor;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Signature {
    Text { signature: String },
    Call { id: String, signature: String },
}

impl Signature {
    pub(super) fn read(reasoning: &Reasoning) -> Option<Signature> {
        Signature::deserialize(reasoning.replay(Vendor::Antigravity)?).ok()
    }
}

impl From<Signature> for Content {
    fn from(signature: Signature) -> Content {
        Content::Reasoning(Reasoning::opaque(Vendor::Antigravity, "", json!(signature)))
    }
}
