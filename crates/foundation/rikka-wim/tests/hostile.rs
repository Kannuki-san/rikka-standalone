use rikka_wim::{Error, Wim};
use sha1::{Digest, Sha1};

const IS_METADATA: u8 = 0x02;
const IS_SOLID: u8 = 0x10;
const IS_DIRECTORY: u32 = 0x10;
const HEADER_LEN: usize = 208;
const ENTRY_LEN: usize = 104;

struct Resource {
    flags: u8,
    offset: usize,
    stored: usize,
    original: u64,
}

impl Resource {
    fn encode(&self) -> Vec<u8> {
        let mut bytes = (self.stored as u64).to_le_bytes().to_vec();
        bytes[7] = self.flags;
        bytes.extend((self.offset as u64).to_le_bytes());
        bytes.extend(self.original.to_le_bytes());
        bytes
    }

    fn plain(flags: u8, offset: usize, len: usize) -> Resource {
        Resource {
            flags,
            offset,
            stored: len,
            original: len as u64,
        }
    }
}

fn wim(body: &[u8], images: u32, resources: &[Resource]) -> Vec<u8> {
    let table: Vec<u8> = resources
        .iter()
        .flat_map(|resource| {
            let stored = resource.offset..resource.offset + resource.stored;
            let contents = body.get(stored).unwrap_or_default();
            let moved = Resource {
                offset: resource.offset + HEADER_LEN,
                ..*resource
            };
            [&moved.encode()[..], &[0; 6], &Sha1::digest(contents)[..]].concat()
        })
        .collect();
    let xml: Vec<u8> = "<WIM/>".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let table_at = HEADER_LEN + body.len();

    let mut file = vec![0; HEADER_LEN];
    let mut put = |at: usize, bytes: &[u8]| file[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, b"MSWIM\0\0\0");
    put(8, &(HEADER_LEN as u32).to_le_bytes());
    put(42, &1u16.to_le_bytes());
    put(44, &images.to_le_bytes());
    put(48, &Resource::plain(0, table_at, table.len()).encode());
    put(
        72,
        &Resource::plain(0, table_at + table.len(), xml.len()).encode(),
    );
    file.extend(body);
    file.extend(table);
    file.extend(xml);
    file
}

fn entry(len: u64, children_at: usize, name: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; ENTRY_LEN];
    bytes[..8].copy_from_slice(&len.to_le_bytes());
    bytes[8..12].copy_from_slice(&IS_DIRECTORY.to_le_bytes());
    bytes[16..24].copy_from_slice(&(children_at as u64).to_le_bytes());
    bytes[100..102].copy_from_slice(&(name.len() as u16).to_le_bytes());
    bytes.splice(102.., name.iter().copied());
    bytes.resize(bytes.len().next_multiple_of(8).max(ENTRY_LEN), 0);
    bytes
}

fn opened(metadata: &[u8]) -> Result<(), Error> {
    let file = wim(
        metadata,
        1,
        &[Resource::plain(IS_METADATA, 0, metadata.len())],
    );
    Wim::open(&file[..])?.image(1).map(|_| ())
}

#[test]
fn folders_never_share_their_files() {
    const FOLDERS: usize = 600;
    let listed_at = 8 + ENTRY_LEN + 8;
    let shared_at = listed_at + FOLDERS * ENTRY_LEN + 8;
    let long_name = [b'a', 0].repeat(30_000);
    let folders = |children_at: usize| {
        [
            &[0; 8][..],
            &entry(ENTRY_LEN as u64, listed_at, b""),
            &[0; 8],
            &entry(ENTRY_LEN as u64, children_at, b"").repeat(FOLDERS),
            &[0; 8],
            &entry(60_104, 0, &long_name),
            &[0; 8],
        ]
        .concat()
    };
    assert!(opened(&folders(0)).is_ok());
    let shared = opened(&folders(shared_at));
    assert!(matches!(shared, Err(Error::Damaged(_))), "{shared:?}");
}

#[test]
fn endless_lengths_are_refused() {
    let list = [&[0; 8][..], &entry(u64::MAX, 0, b"")].concat();
    assert!(matches!(opened(&list), Err(Error::Damaged(_))));

    let list = [&[0; 8][..], &entry(ENTRY_LEN as u64, 0, b"")].concat();
    let claimed = Resource {
        original: 2 << 30,
        ..Resource::plain(IS_METADATA, 0, list.len())
    };
    let file = wim(&list, 1, &[claimed]);
    let image = Wim::open(&file[..]).and_then(|wim| wim.image(1));
    assert!(matches!(image, Err(Error::Damaged(_))));
}

#[test]
fn repeated_solid_resources_are_not_all_kept() {
    const CHUNKS: usize = 1 << 18;
    let head = [(CHUNKS as u64).to_le_bytes(), [1, 0, 0, 0, 0, 0, 0, 0]].concat();
    let body = [head, vec![0; CHUNKS * 4]].concat();
    let solids = |count: usize| {
        let resources: Vec<Resource> = (0..count)
            .map(|_| Resource {
                original: 1 << 32,
                ..Resource::plain(IS_SOLID, 0, body.len())
            })
            .collect();
        Wim::open(&wim(&body, 0, &resources)[..]).map(|_| ())
    };
    assert!(solids(2).is_ok());
    assert!(matches!(solids(65), Err(Error::Damaged(_))));
}
