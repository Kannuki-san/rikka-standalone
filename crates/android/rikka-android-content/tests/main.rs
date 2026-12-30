use std::fs::File;
use std::io::{Read as _, Seek as _, Write as _};
use std::os::fd::OwnedFd;

use rikka_android_binder::{Caller, Error, Exception, Reader, Result, Writer};
use rikka_android_content::{Asking, Cell, Provider, Refusal, Remote, Table, serve};
use rikka_android_types::codecs::Extras;
use rikka_android_types::{Bundle, Codec as _, Uri, Variant};

const INTERFACE: &str = "android.content.IContentProvider";
const CALL: u32 = 21;
const ARGUMENTS: &str = "android:query-arg-sql-selection-args";

struct Shelf;

fn numbers(count: i64) -> Table {
    let mut table = Table::new(["number", "name", "half", "bytes", "nothing"]);
    for number in 0..count {
        table.add(|column| match column {
            "number" => number.into(),
            "name" => format!("第{number}巻").into(),
            "half" => Cell::Real(number as f64 / 2.0),
            "bytes" => Cell::Bytes(vec![number as u8; 100]),
            _ => Cell::Null,
        });
    }
    table
}

impl Provider for Shelf {
    fn query(
        &self,
        asking: &Asking,
        address: &Uri,
        columns: Option<&[String]>,
        extras: Option<&Bundle>,
    ) -> std::result::Result<Table, Refusal> {
        assert_eq!(asking.caller, Caller::own());
        assert_eq!(asking.package.as_deref(), Some("android"));
        assert_eq!(columns, Some(["name".to_owned()].as_slice()));
        match address.path() {
            Some("/few") => Ok(numbers(3)),
            Some("/many") => Ok(numbers(50_000)),
            Some("/none") => Ok(numbers(0)),
            Some("/asked") => {
                let asked = extras.and_then(|extras| extras.texts(ARGUMENTS));
                assert_eq!(asked.as_deref(), Some(["first".to_owned()].as_slice()));
                Ok(numbers(1))
            }
            _ => Err(Refusal::Invalid("no such shelf".to_owned())),
        }
    }

    fn kind(&self, _: &Asking, _: &Uri) -> std::result::Result<Option<String>, Refusal> {
        Ok(Some("text/plain".to_owned()))
    }

    fn open(&self, _: &Asking, address: &Uri, mode: &str) -> std::result::Result<OwnedFd, Refusal> {
        assert_eq!(mode, "r");
        match address.path() {
            Some("/file") => {
                let mut file = tempfile::tempfile().unwrap();
                file.write_all("中身".as_bytes()).unwrap();
                file.rewind().unwrap();
                Ok(file.into())
            }
            Some("/secret") => Err(Refusal::Forbidden("not yours".to_owned())),
            _ => Err(Refusal::NotFound("nothing there".to_owned())),
        }
    }

    fn call(
        &self,
        _: &Asking,
        method: &str,
        argument: Option<&str>,
        extras: Option<&Bundle>,
    ) -> std::result::Result<Option<Bundle>, Refusal> {
        assert_eq!((method, argument), ("add", Some("two")));
        let given = extras.and_then(|extras| extras.int("given")).unwrap_or(0);
        Ok(Some(Bundle::new().with("sum", Variant::Int(given + 2))))
    }
}

fn shelf() -> Remote {
    Remote::new(serve(Shelf))
}

fn at(path: &str) -> Uri {
    Uri(format!("content://shelf/{path}"))
}

fn number_of(error: &Error) -> i32 {
    match error {
        Error::Exception {
            exception: Exception::ServiceSpecific,
            code,
            ..
        } => *code,
        error => panic!("not refused as databases do: {error:?}"),
    }
}

#[test]
fn tables_arrive_whole_however_long_they_are() {
    let cases: [(_, &[&str], _); 4] = [
        ("none", &[], 0),
        ("few", &[], 3),
        ("many", &[], 50_000),
        ("asked", &["first"], 1),
    ];
    for (path, arguments, count) in cases {
        let table = shelf().query(&at(path), &["name"], arguments);
        let table = table.unwrap().unwrap();
        assert!(table == numbers(count), "{path} is another table");
    }
}

#[test]
fn files_and_their_types_are_told() {
    let file = shelf().open(&at("file"), "r").unwrap().unwrap();
    let mut contents = String::new();
    File::from(file).read_to_string(&mut contents).unwrap();
    assert_eq!(contents, "中身");
    assert_eq!(
        shelf().kind(&at("file")).unwrap().as_deref(),
        Some("text/plain")
    );
}

#[test]
fn refusals_say_why() {
    assert_eq!(number_of(&shelf().open(&at("gone"), "r").unwrap_err()), 1);
    assert_eq!(
        number_of(&shelf().query(&at("gone"), &["name"], &[]).unwrap_err()),
        2
    );
    let secret = shelf().open(&at("secret"), "r").unwrap_err();
    assert!(matches!(
        secret,
        Error::Exception {
            exception: Exception::Security,
            ..
        }
    ));
}

#[test]
fn own_methods_of_a_provider_take_and_give_values() {
    let mut data = Writer::for_interface(INTERFACE);
    data.sized(|data| {
        [1, 10_000, 0]
            .into_iter()
            .for_each(|number| data.i32(number));
        data.string8(Some("sh.rikka.test"));
    });
    data.string("shelf");
    data.string("add");
    data.string("two");
    Extras::write(
        &Some(Bundle::new().with("given", Variant::Int(40))),
        &mut data,
    );
    let answer: Result<Reader> = serve(Shelf).call(CALL, data);
    let mut answer = answer.unwrap();
    answer.status().unwrap();
    let sum = Extras::read(&mut answer).unwrap().unwrap();
    assert_eq!(sum.int("sum"), Some(42));
}
