use std::os::fd::OwnedFd;

use rikka_android_binder::{
    Binder, Call, Caller, Error, Exception, Object, ParcelFile, Parcelable as _, Reader,
    Stability, Writer,
};
use rikka_android_interfaces::android::os::IRemoteCallbackProxy;
use rikka_android_types::codecs::Extras;
use rikka_android_types::{Bundle, Codec as _, Uri, Variant};


use crate::table::Table;
use crate::{INTERFACE, call, cursor};

/// Why a provider does not do what an app asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Nothing is at the address.
    NotFound(String),
    /// The question makes no sense.
    Invalid(String),
    /// The provider never does this.
    Unsupported,
    /// The app may not have this.
    Forbidden(String),
}

/// Who asks a provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asking {
    pub caller: Caller,
    /// The package the app says it is.
    pub package: Option<String>,
}

type Answer<T> = Result<T, Refusal>;

/// Offers something under addresses.
pub trait Provider: Send + Sync + 'static {
    /// Tells what is at an address, in columns of these names if there are any.
    fn query(
        &self,
        asking: &Asking,
        address: &Uri,
        columns: Option<&[String]>,
        extras: Option<&Bundle>,
    ) -> Answer<Table>;

    /// The type of what is at an address, by its MIME name.
    fn kind(&self, asking: &Asking, address: &Uri) -> Answer<Option<String>>;

    /// Opens what is at an address, to read or write it as `mode` says.
    fn open(&self, asking: &Asking, address: &Uri, mode: &str) -> Answer<OwnedFd>;

    /// Removes what is at an address, and tells how many things that were.
    fn delete(&self, _: &Asking, _: &Uri) -> Answer<i32> {
        Err(Refusal::Unsupported)
    }

    /// Does something this provider alone has a name for.
    fn call(
        &self,
        asking: &Asking,
        method: &str,
        argument: Option<&str>,
        extras: Option<&Bundle>,
    ) -> Answer<Option<Bundle>>;
}

/// Makes a provider something apps can call.
pub fn serve(provider: impl Provider) -> Binder {
    Binder::new(Served(provider))
}

struct Served<T>(T);

impl<T: Provider> Object for Served<T> {
    fn descriptor(&self) -> &str {
        INTERFACE
    }

    fn stability(&self) -> Stability {
        Stability::System
    }

    fn transact(&self, call: Call) -> rikka_android_binder::Result<Writer> {
        const OPENING: [u32; 3] = [
            call::OPEN_FILE,
            call::OPEN_ASSET_FILE,
            call::OPEN_TYPED_ASSET_FILE,
        ];
        let is_opening = OPENING.contains(&call.code);
        match self.answer(call) {
            Ok(answer) => Ok(answer),
            Err(Failure::Refused(Refusal::NotFound(message))) if !is_opening => {
                refused(Refusal::Invalid(message))
            }
            Err(Failure::Refused(refusal)) => refused(refusal),
            Err(Failure::Broken(error)) => Err(error),
        }
    }
}

enum Failure {
    Refused(Refusal),
    Broken(Error),
}

impl From<Refusal> for Failure {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Broken(error)
    }
}

/// Says why as the database classes of Android do, which have numbers of
/// their own.
fn refused(refusal: Refusal) -> rikka_android_binder::Result<Writer> {
    const NOT_FOUND: i32 = 1;
    const ILLEGAL_ARGUMENT: i32 = 2;
    const UNSUPPORTED: i32 = 3;
    let (code, message) = match refusal {
        Refusal::NotFound(message) => (NOT_FOUND, message),
        Refusal::Invalid(message) => (ILLEGAL_ARGUMENT, message),
        Refusal::Unsupported => (UNSUPPORTED, "provider does not do this".to_owned()),
        Refusal::Forbidden(message) => {
            return Err(Error::exception(Exception::Security, message));
        }
    };
    let mut answer = Writer::new();
    answer.i32(code);
    answer.string(&message);
    Ok(answer)
}

fn read_asking(data: &mut Reader, caller: Caller) -> rikka_android_binder::Result<Asking> {
    let package = data.sized(|data, _| {
        let _process = data.i32()?;
        let _user = data.i32()?;
        let _device = data.i32()?;
        data.string8()
    })?;
    Ok(Asking { caller, package })
}

fn read_address(data: &mut Reader) -> rikka_android_binder::Result<Uri> {
    Ok(Uri::read(data)?.without_user())
}

impl<T: Provider> Served<T> {
    /// Tells a type over a callback, which apps use that do not want to wait.
    fn tell_kind(&self, asking: &Asking, data: &mut Reader) -> Result<(), Failure> {
        const RESULT: &str = "result";
        let address = read_address(data)?;
        let callback = data.binder()?.ok_or(Error::Parcel)?;
        let kind = self.0.kind(asking, &address).ok().flatten();
        let kind = kind.map_or(Variant::Null, Variant::Text);
        let result = Bundle::new().with(RESULT, kind);
        IRemoteCallbackProxy(callback).send_result(&Some(result))?;
        Ok(())
    }

    fn answer(&self, call: Call) -> Result<Writer, Failure> {
        let Call {
            code,
            caller,
            mut data,
            ..
        } = call;
        data.interface()?;
        let data = &mut data;
        let mut answer = Writer::new();
        answer.status(None);
        if code == call::CREATE_CANCELATION_SIGNAL {
            answer.binder(Some(&Binder::new(Signal)));
            return Ok(answer);
        }
        if code == call::GET_TYPE_ANONYMOUS_ASYNC {
            let asking = Asking {
                caller,
                package: None,
            };
            self.tell_kind(&asking, data)?;
            return Ok(answer);
        }
        let asking = read_asking(data, caller)?;
        match code {
            call::QUERY => {
                let address = read_address(data)?;
                let columns = data.i32()?;
                let columns: Vec<_> = (0..columns.max(0))
                    .map(|_| data.string())
                    .collect::<Result<_, _>>()?;
                let columns = (!columns.is_empty()).then_some(columns);
                let extras = Extras::read(data)?;
                let table = self
                    .0
                    .query(&asking, &address, columns.as_deref(), extras.as_ref());
                match table {
                    Ok(table) => {
                        answer.i32(1);
                        cursor::write(&mut answer, table);
                    }
                    Err(Refusal::NotFound(_)) => answer.i32(0),
                    Err(refusal) => return Err(refusal.into()),
                }
            }
            call::GET_TYPE => {
                let kind = self.0.kind(&asking, &read_address(data)?)?;
                answer.optional_string(kind.as_deref());
            }
            call::GET_TYPE_ASYNC => self.tell_kind(&asking, data)?,
            call::GET_STREAM_TYPES => {
                let kind = self.0.kind(&asking, &read_address(data)?)?;
                match kind {
                    Some(kind) => answer.list([kind], |answer, kind| answer.string(&kind)),
                    None => answer.i32(-1),
                }
            }
            call::OPEN_FILE | call::OPEN_ASSET_FILE => {
                let address = read_address(data)?;
                let mode = data.string()?;
                let file = self.0.open(&asking, &address, &mode)?;
                write_file(&mut answer, file, code == call::OPEN_ASSET_FILE);
            }
            call::OPEN_TYPED_ASSET_FILE => {
                let file = self.0.open(&asking, &read_address(data)?, "r")?;
                write_file(&mut answer, file, true);
            }
            call::CALL => {
                let _authority = data.optional_string()?;
                let method = data.string()?;
                let argument = data.optional_string()?;
                let extras = Extras::read(data)?;
                let result = self
                    .0
                    .call(&asking, &method, argument.as_deref(), extras.as_ref())?;
                Extras::write(&result, &mut answer);
            }
            call::DELETE => answer.i32(self.0.delete(&asking, &read_address(data)?)?),
            call::CANONICALIZE | call::UNCANONICALIZE => read_address(data)?.write(&mut answer),
            call::REFRESH => answer.i32(-1),
            call::CHECK_URI_PERMISSION => answer.i32(-1),
            call::INSERT | call::BULK_INSERT | call::UPDATE | call::APPLY_BATCH => {
                return Err(Refusal::Unsupported.into());
            }
            code => return Err(Error::UnknownTransaction(code).into()),
        }
        Ok(answer)
    }
}

/// Writes a file, and for an asset which part of it is meant: all.
fn write_file(answer: &mut Writer, file: OwnedFd, is_asset: bool) {
    const WHOLE: i64 = -1;
    answer.i32(1);
    ParcelFile(file).write(answer);
    if is_asset {
        answer.i64(0);
        answer.i64(WHOLE);
        answer.i32(0);
    }
}

/// Takes the wish to stop something, which is always done by then.
struct Signal;

impl Object for Signal {
    fn descriptor(&self) -> &str {
        "android.os.ICancellationSignal"
    }

    fn transact(&self, _: Call) -> rikka_android_binder::Result<Writer> {
        Ok(Writer::new())
    }
}
