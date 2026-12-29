use std::io::{Read as _, Seek as _, Write as _};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use rikka_android_binder::{Binder, Call, Error, Exception, Object, Reader, Result, Writer};

const ECHO: u32 = 1;
const COUNT: u32 = 2;
const REFUSE: u32 = 3;
const NAME: &str = "rikka.test.IEcho";

struct Echo {
    calls: Arc<AtomicU32>,
    write: fn(&mut Reader, &mut Writer) -> Result<()>,
}

impl Object for Echo {
    fn descriptor(&self) -> &str {
        NAME
    }

    fn transact(&self, mut call: Call) -> Result<Writer> {
        assert_eq!(call.data.interface()?, NAME);
        self.calls.fetch_add(1, Ordering::Relaxed);
        let mut answer = Writer::new();
        answer.status(None);
        match call.code {
            ECHO => (self.write)(&mut call.data, &mut answer)?,
            COUNT => answer.u32(self.calls.load(Ordering::Relaxed)),
            REFUSE => return Err(Error::service_specific(7, "refused")),
            code => return Err(Error::UnknownTransaction(code)),
        }
        Ok(answer)
    }
}

fn echo(
    data: impl FnOnce(&mut Writer),
    write: fn(&mut Reader, &mut Writer) -> Result<()>,
) -> Result<Reader> {
    let object = Binder::new(Echo {
        calls: Arc::default(),
        write,
    });
    let mut parcel = Writer::for_interface(NAME);
    data(&mut parcel);
    let mut answer = object.call(ECHO, parcel)?;
    answer.status()?;
    Ok(answer)
}

#[test]
fn values_arrive_as_they_were_written() {
    let mut answer = echo(
        |data| {
            data.i32(-5);
            data.i64(i64::MIN);
            data.f32(0.5);
            data.f64(-2.25);
            data.bool(true);
            data.string("絵文字🦊");
            data.optional_string(None);
            data.string8(Some("utf8é"));
            data.bytes(Some(&[1, 2, 3]));
            data.list(["a", "bc"], |data, text| data.string(text));
            data.optional(Some(9), Writer::i32);
            data.sized(|data| {
                data.i32(1);
                data.i32(2);
            });
            data.i32(77);
        },
        |data, answer| {
            answer.i32(data.i32()?);
            answer.i64(data.i64()?);
            answer.f32(data.f32()?);
            answer.f64(data.f64()?);
            answer.bool(data.bool()?);
            answer.string(&data.string()?);
            answer.optional_string(data.optional_string()?.as_deref());
            answer.string8(data.string8()?.as_deref());
            answer.bytes(data.bytes()?.as_deref());
            answer.list(data.list(Reader::string)?, |answer, text| {
                answer.string(&text)
            });
            answer.optional(data.optional(Reader::i32)?, Writer::i32);
            answer.i32(data.sized(|data, _| data.i32())?);
            answer.i32(data.i32()?);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(answer.i32().unwrap(), -5);
    assert_eq!(answer.i64().unwrap(), i64::MIN);
    assert_eq!(answer.f32().unwrap(), 0.5);
    assert_eq!(answer.f64().unwrap(), -2.25);
    assert!(answer.bool().unwrap());
    assert_eq!(answer.string().unwrap(), "絵文字🦊");
    assert_eq!(answer.optional_string().unwrap(), None);
    assert_eq!(answer.string8().unwrap().as_deref(), Some("utf8é"));
    assert_eq!(answer.bytes().unwrap(), Some(vec![1, 2, 3]));
    assert_eq!(answer.list(Reader::string).unwrap(), ["a", "bc"]);
    assert_eq!(answer.optional(Reader::i32).unwrap(), Some(9));
    assert_eq!(answer.i32().unwrap(), 1);
    assert_eq!(answer.i32().unwrap(), 77);
    assert_eq!(answer.remaining(), 0);
}

#[test]
fn objects_keep_their_identity() {
    let inner = Binder::new(Echo {
        calls: Arc::default(),
        write: |_, _| Ok(()),
    });
    let mut answer = echo(
        |data| {
            data.binder(Some(&inner));
            data.binder(None);
        },
        |data, answer| {
            answer.binder(data.binder()?.as_ref());
            answer.binder(data.binder()?.as_ref());
            Ok(())
        },
    )
    .unwrap();
    let returned = answer.binder().unwrap().unwrap();
    assert!(returned == inner);
    assert!(answer.binder().unwrap().is_none());
    let mut count = returned.call(COUNT, Writer::for_interface(NAME)).unwrap();
    count.status().unwrap();
    assert_eq!(count.u32().unwrap(), 1);
    assert!(returned.is_alive());
}

#[test]
fn files_are_shared() {
    let mut file = tempfile::tempfile().unwrap();
    let mut answer = echo(
        |data| data.file(&file),
        |data, answer| {
            answer.file(data.file()?);
            Ok(())
        },
    )
    .unwrap();
    let mut copy = std::fs::File::from(answer.file().unwrap());
    drop(answer);
    copy.write_all(b"shared").unwrap();
    file.rewind().unwrap();
    let mut text = String::new();
    file.read_to_string(&mut text).unwrap();
    assert_eq!(text, "shared");
}

#[test]
fn exceptions_reach_the_caller() {
    let object = Binder::new(Echo {
        calls: Arc::default(),
        write: |_, _| Ok(()),
    });
    let mut answer = object.call(REFUSE, Writer::for_interface(NAME)).unwrap();
    match answer.status() {
        Err(Error::Exception {
            exception: Exception::ServiceSpecific,
            code: 7,
            message,
        }) => assert_eq!(message, "refused"),
        other => panic!("{other:?}"),
    }
    let unknown = object.call(99, Writer::for_interface(NAME));
    assert!(matches!(unknown, Err(Error::UnknownTransaction(99))));
}

#[test]
fn broken_parcels_are_refused() {
    for data in [
        |data: &mut Writer| data.i32(i32::MAX),
        |data: &mut Writer| data.i32(3),
        |_: &mut Writer| (),
    ] {
        let result = echo(data, |data, _| data.string().map(|_| ()));
        assert!(result.is_err());
    }
    let forged = echo(
        |data| {
            [0x7362_2a85, 0, 8, 0, 8, 0, 0]
                .into_iter()
                .for_each(|word| data.i32(word))
        },
        |data, _| data.binder().map(|_| ()),
    );
    assert!(forged.is_err());
}

#[test]
fn arguments_that_older_callers_leave_out_are_zero() {
    let mut data = Writer::new();
    data.i32(5);
    let mut data = Reader::from(data);
    data.end_in_zeros();
    assert_eq!(data.i32().unwrap(), 5);
    assert_eq!(data.i64().unwrap(), 0);
    assert!(!data.bool().unwrap());
}
