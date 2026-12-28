use std::io;
use std::sync::atomic::{AtomicBool, Ordering};

use rikka_fs::ReadAt;
use rikka_test_property::check;
use rikka_wim::{Error, File, Wim};

const IMAGES: [&[u8]; 3] = [
    include_bytes!("data/lzx.wim"),
    include_bytes!("data/xpress.wim"),
    include_bytes!("data/lzms-solid.esd"),
];

fn read_all(bytes: &[u8]) -> Result<(), Error> {
    fn read_below(wim: &Wim<&[u8]>, file: &File) -> Result<(), Error> {
        if let Some(blob) = file.contents.and_then(|hash| wim.blob(&hash)) {
            wim.reader().read(blob, |_| Ok(()))?;
        }
        file.children
            .iter()
            .try_for_each(|child| read_below(wim, child))
    }
    let wim = Wim::open(bytes)?;
    read_below(&wim, &wim.image(1)?.root)
}

#[test]
fn damaged_images_fail_instead_of_crashing() {
    check(
        |source| {
            let image = source.below(IMAGES.len());
            source.vec(1..6, |source| {
                let at = source.below(IMAGES[image].len());
                (image, at, source.int(0..=u8::MAX))
            })
        },
        |changes| {
            let mut bytes = IMAGES[changes[0].0].to_vec();
            for (_, at, byte) in changes {
                bytes[at] = byte;
            }
            let _ = read_all(&bytes);
        },
    );
}

#[test]
fn cut_off_images_are_refused() {
    for image in IMAGES {
        assert!(read_all(&image[..image.len() / 2]).is_err());
        assert!(matches!(
            read_all(b"PK\x03\x04"),
            Err(Error::Read(_) | Error::Foreign)
        ));
    }
}

struct Failing<'a> {
    bytes: &'a [u8],
    is_gone: AtomicBool,
}

impl ReadAt for Failing<'_> {
    fn read_exact_at(&self, buffer: &mut [u8], offset: u64) -> io::Result<()> {
        if self.is_gone.load(Ordering::Relaxed) {
            return Err(io::ErrorKind::ConnectionReset.into());
        }
        self.bytes.read_exact_at(buffer, offset)
    }

    fn size(&self) -> io::Result<u64> {
        Ok(self.bytes.len() as u64)
    }
}

#[test]
fn a_source_that_fails_is_not_a_damaged_image() {
    for bytes in IMAGES {
        let source = Failing {
            bytes,
            is_gone: AtomicBool::new(false),
        };
        let wim = Wim::open(&source).expect("the image is one");
        let mut files = vec![wim.image(1).expect("it has an image").root];
        let mut contents = Vec::new();
        while let Some(file) = files.pop() {
            contents.extend(file.contents.and_then(|hash| wim.blob(&hash)));
            files.extend(file.children);
        }
        let blob = contents.first().expect("the image has files");
        source.is_gone.store(true, Ordering::Relaxed);
        let mut reader = wim.reader();
        let failed = reader.read(blob, |_| Ok(()));
        assert!(matches!(failed, Err(Error::Read(_))), "{failed:?}");
        source.is_gone.store(false, Ordering::Relaxed);
        reader.read(blob, |_| Ok(())).expect("the source is back");
    }
}
