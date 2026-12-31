use discord_dave::{Dave, Input, Reply};
use openmls::prelude::tls_codec::{DeserializeBytes as _, Serialize as _, VLBytes};
use openmls::prelude::{
    BasicCredential, Ciphersuite, ExternalProposal, ExternalSender, GroupEpoch, GroupId,
    KeyPackageIn, OpenMlsProvider as _, ProtocolVersion, SenderExtensionIndex,
};
use openmls_basic_credential::SignatureKeyPair;
use openmls_rust_crypto::OpenMlsRustCrypto;

pub(crate) const CHANNEL: u64 = 1_234_567_890;
pub(crate) const CALLER: u64 = 1_234_123_412_341_234;
pub(crate) const GUEST: u64 = 5_678_567_856_785_678;

const VERSION: u16 = 1;
const EVERYONE: [u64; 2] = [CALLER, GUEST];
const CIPHERSUITE: Ciphersuite = Ciphersuite::MLS_128_DHKEMP256_AES128GCM_SHA256_P256;

pub(crate) struct Gateway {
    provider: OpenMlsRustCrypto,
    signer: SignatureKeyPair,
    sender: ExternalSender,
}

pub(crate) struct Side {
    pub(crate) dave: Dave,
    key_package: Vec<u8>,
}

impl Gateway {
    pub(crate) fn new() -> Gateway {
        let signer = SignatureKeyPair::new(CIPHERSUITE.signature_algorithm()).unwrap();
        let sender = ExternalSender::new(
            signer.public().into(),
            BasicCredential::new(vec![0, 1, 1, 0]).into(),
        );
        Gateway {
            provider: OpenMlsRustCrypto::default(),
            signer,
            sender,
        }
    }

    pub(crate) fn connect(&self, user: u64) -> Side {
        let mut replies = Vec::new();
        let mut dave = Dave::new(user, CHANNEL, VERSION, &mut replies).unwrap();
        let [Reply::KeyPackage(key_package)] = &replies[..] else {
            panic!("joining asks for something else than a key package: {replies:?}");
        };
        let key_package = key_package.clone();
        let sender = self.sender.tls_serialize_detached().unwrap();
        assert_eq!(told(&mut dave, Input::ExternalSender(sender)), []);
        Side { dave, key_package }
    }

    /// Brings `guest` into the group of `caller` as `transition`, without executing it.
    pub(crate) fn introduce(&self, caller: &mut Side, guest: &mut Side, transition: u16) {
        let proposed = Input::Proposals {
            revoke: false,
            proposals: self.proposal_to_add(&guest.key_package),
        };
        let mut answer = told(&mut caller.dave, proposed);
        let Some(Reply::CommitWelcome {
            commit,
            welcome: Some(welcome),
        }) = answer.pop()
        else {
            panic!("a proposal is answered with something else than a commit: {answer:?}");
        };
        let ready = match transition {
            0 => Vec::new(),
            _ => vec![Reply::TransitionReady(transition)],
        };
        let committed = told(&mut caller.dave, Input::Commit { transition, commit });
        assert_eq!(committed, ready);
        let welcomed = told(
            &mut guest.dave,
            Input::Welcome {
                transition,
                welcome,
            },
        );
        assert_eq!(welcomed, ready);
    }

    fn proposal_to_add(&self, key_package: &[u8]) -> Vec<u8> {
        let key_package = KeyPackageIn::tls_deserialize_exact_bytes(key_package)
            .unwrap()
            .validate(self.provider.crypto(), ProtocolVersion::Mls10)
            .unwrap();
        let proposal = ExternalProposal::new_add::<OpenMlsRustCrypto>(
            key_package,
            GroupId::from_slice(&CHANNEL.to_be_bytes()),
            GroupEpoch::from(0),
            &self.signer,
            SenderExtensionIndex::new(0),
        )
        .unwrap();
        VLBytes::new(proposal.tls_serialize_detached().unwrap())
            .tls_serialize_detached()
            .unwrap()
    }
}

pub(crate) fn told(dave: &mut Dave, input: Input) -> Vec<Reply> {
    let mut replies = Vec::new();
    dave.handle(input, &EVERYONE, &mut replies).unwrap();
    replies
}
