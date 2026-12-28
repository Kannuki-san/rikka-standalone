use rikka_llm::Result;
use rikka_llm::wire::{Opening, Sealing};
use rikka_proton_pgp::PublicKey;
use serde_json::{Value, json};

use crate::answer::Answer;
use crate::cipher::{self, Cipher};
use crate::request;

const LUMO_KEY: &str = include_str!("lumo-prod-2.asc");
const CLIENT: &str = "frontend";
const TARGET: &str = "message";

/// Lumo's user-to-Lumo encryption: every request gets a fresh key that only Lumo's inference
/// servers can unwrap, and messages, images, tool calls and answers travel under it.
#[derive(Clone, Debug)]
pub struct Encryption {
    recipient: PublicKey,
}

impl Encryption {
    #[must_use]
    pub fn to(recipient: PublicKey) -> Encryption {
        Encryption { recipient }
    }

    pub fn to_lumo() -> Result<Encryption> {
        PublicKey::import(LUMO_KEY)
            .map(Encryption::to)
            .map_err(cipher::unencrypted)
    }
}

impl Sealing for Encryption {
    fn seal(&self, body: Value) -> Result<(Value, Box<dyn Opening>)> {
        let cipher = Cipher::generate();
        let mut sealed = request::sealed(body, &cipher)?;
        sealed["lumo"] = json!({
            "client_type": CLIENT,
            "target": TARGET,
            "request_key": cipher.wrapped_for(&self.recipient)?,
            "request_id": cipher.request(),
        });
        Ok((sealed, Box::new(Answer::new(cipher))))
    }
}
