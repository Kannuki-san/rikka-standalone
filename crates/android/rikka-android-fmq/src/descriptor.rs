use rikka_android_binder::{Error, ParcelFile, Parcelable, Reader, Result, Writer};

/// A part of the shared memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Region {
    pub(crate) offset: usize,
    pub(crate) len: usize,
}

/// How another process finds a queue: an `MQDescriptor` of Android.
#[derive(Clone, Debug)]
pub struct Descriptor {
    pub(crate) memory: ParcelFile,
    /// The places of what was read, what was written, the items, and the bell.
    pub(crate) regions: Vec<Region>,
    pub(crate) item_len: usize,
}

const ONE_READER: i32 = 1;

impl Parcelable for Descriptor {
    fn write(&self, parcel: &mut Writer) {
        const PRESENT: i32 = 1;
        const ONLY_FILE: i32 = 0;
        parcel.sized(|parcel| {
            parcel.list(&self.regions, |parcel, region| {
                parcel.i32(PRESENT);
                parcel.sized(|parcel| {
                    parcel.i32(ONLY_FILE);
                    parcel.i32(region.offset as i32);
                    parcel.i64(region.len as i64);
                });
            });
            parcel.i32(PRESENT);
            parcel.sized(|parcel| {
                parcel.i32(1);
                parcel.i32(PRESENT);
                self.memory.write(parcel);
                parcel.i32(0);
            });
            parcel.i32(self.item_len as i32);
            parcel.i32(ONE_READER);
        });
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        let size = |value: i64| usize::try_from(value).map_err(|_| Error::Parcel);
        parcel.sized(|parcel, _| {
            let regions = parcel.list(|parcel| {
                let _is_there = parcel.bool()?;
                parcel.sized(|parcel, _| {
                    let _file = parcel.i32()?;
                    Ok(Region {
                        offset: size(parcel.i32()?.into())?,
                        len: size(parcel.i64()?)?,
                    })
                })
            })?;
            let _is_there = parcel.bool()?;
            let mut files = parcel.sized(|parcel, _| {
                let files = parcel.list(|parcel| {
                    let _is_there = parcel.bool()?;
                    ParcelFile::read(parcel)
                })?;
                parcel.list(Reader::i32)?;
                Ok(files)
            })?;
            let item_len = size(parcel.i32()?.into())?;
            let _flags = parcel.i32()?;
            match files.pop() {
                Some(memory) if files.is_empty() => Ok(Self {
                    memory,
                    regions,
                    item_len,
                }),
                _ => Err(Error::Parcel),
            }
        })
    }
}
