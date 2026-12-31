use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::StreamExt as _;
use rikka_ui::{Delivery, DragOffer, Offer};
use rikka_worker::block_on_timeout;
use shell_kit::StateFile;
use shell_stash::{Item, Stash};

const FILE: &str = "stash.json";

const PATIENCE: Duration = Duration::from_secs(20);

pub(crate) const UNNAMED: &str = "Picture";

pub(crate) const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

struct Given(Offer);

impl Delivery for Given {
    fn read(&self, mime: &str) -> io::Result<Vec<u8>> {
        self.0
            .data(mime)
            .map(|data| data.to_vec())
            .ok_or_else(|| io::Error::other("not offered"))
    }
}

pub(crate) fn offered(offer: Offer) -> DragOffer {
    let mimes: Vec<String> = offer.mime_types().map(str::to_owned).collect();
    DragOffer::new(mimes).delivered_by(Given(offer))
}

pub(crate) fn dragged(files: &[&Path]) -> DragOffer {
    let uris: Vec<String> = files
        .iter()
        .map(|file| rikka_open::path_to_uri(file))
        .collect();
    offered(Offer::uris(&uris))
}

pub(crate) fn file() -> StateFile {
    StateFile::state(FILE).expect("state directory")
}

pub(crate) fn open() -> Stash {
    Stash::open(Some(file()))
}

pub(crate) fn reopened(stash: Stash) -> Stash {
    file().flush();
    drop(stash);
    open()
}

pub(crate) fn paths(items: &[Item]) -> Vec<PathBuf> {
    items.iter().map(|item| item.path().to_path_buf()).collect()
}

pub(crate) fn wait_for(stash: &Stash, expected: &[&Path]) {
    let mut changes = std::pin::pin!(stash.changes());
    let settled = async {
        while paths(&stash.items()) != expected {
            changes.next().await.expect("the stash is open");
        }
    };
    let settled = block_on_timeout(settled, PATIENCE);
    assert!(
        settled.is_some(),
        "held {:?}, not {expected:?}",
        stash.items()
    );
}
