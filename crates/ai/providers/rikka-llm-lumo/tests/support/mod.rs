use rikka_llm::Model;
use rikka_llm::wire::{Completions, CompletionsDialect, Transport, endpoint};
use rikka_llm_lumo::Encryption;
use rikka_net::HeaderMap;
use rikka_proton_api::base64;
use rikka_proton_pgp::{Pgp, PrivateKey, SymmetricKey};
use rikka_test_llm::{Reply, Server};
use rikka_test_proton::new_key;
use serde_json::Value;

pub(crate) struct Exchange {
    key: SymmetricKey,
    id: String,
}

impl Exchange {
    fn of(body: &Value, private: &PrivateKey) -> Exchange {
        let wrapped = base64::decode(body["lumo"]["request_key"].as_str().unwrap()).unwrap();
        let key = Pgp::new()
            .decrypt()
            .with_key(private.clone())
            .message(wrapped)
            .unwrap();
        Exchange {
            key: SymmetricKey::from_bytes(key.data()).unwrap(),
            id: body["lumo"]["request_id"].as_str().unwrap().to_owned(),
        }
    }

    pub(crate) fn read(&self, sealed: &Value) -> Vec<u8> {
        let sealed = base64::decode(sealed.as_str().unwrap()).unwrap();
        self.key
            .open(sealed, format!("lumo.request.{}.turn", self.id))
            .expect("the turn should be sealed for this request")
    }

    pub(crate) fn text(&self, sealed: &Value) -> String {
        String::from_utf8(self.read(sealed)).unwrap()
    }

    pub(crate) fn seal(&self, chunk: &str) -> String {
        let context = format!("lumo.response.{}.chunk", self.id);
        base64::encode(self.key.seal(chunk, context).unwrap())
    }
}

pub(crate) fn lumo(
    answer: impl Fn(&Value, &Exchange) -> Vec<String> + Send + Sync + 'static,
) -> (Server, Model) {
    let private = new_key(&Pgp::new(), "support@proton.me");
    let public = private.public_key();
    let server = Server::routed(move |asked| {
        let body = asked.body().expect("a chat request has a body");
        let frames = answer(body, &Exchange::of(body, &private));
        Reply::events(&frames.iter().map(String::as_str).collect::<Vec<_>>())
    });
    let transport = Transport::new(endpoint(server.url()).unwrap(), HeaderMap::new()).unwrap();
    let model = Completions::new(transport, "lumo-max", CompletionsDialect::Compatible)
        .sealed(Encryption::to(public))
        .build();
    (server, model)
}
