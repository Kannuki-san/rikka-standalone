use std::os::fd::OwnedFd;

use rikka_android_binder::{
    Binder, Call, Error, Object, ParcelFile, Parcelable as _, Reader, Result, Writer,
};
use rikka_android_types::codecs::Extras;
use rikka_android_types::{Bundle, Codec as _, Uri, Variant};

use crate::table::Table;
use crate::{INTERFACE, call, cursor};

/// The provider of an app.
#[derive(Clone, Debug)]
pub struct Remote {
    provider: Binder,
    package: &'static str,
}

const PACKAGE: &str = "android";
const ARGUMENTS: &str = "android:query-arg-sql-selection-args";
const NOT_FOUND: i32 = 1;
const LAST_OF_DATABASES: i32 = 11;

struct Unmoved;

impl Object for Unmoved {
    fn descriptor(&self) -> &str {
        "android.database.IContentObserver"
    }

    fn transact(&self, _: Call) -> Result<Writer> {
        Ok(Writer::new())
    }
}

impl Remote {
    /// Reaches a provider as Android itself.
    #[must_use]
    pub fn new(provider: Binder) -> Self {
        Self {
            provider,
            package: PACKAGE,
        }
    }

    /// Asks on behalf of a package, for providers that answer only some.
    #[must_use]
    pub fn on_behalf_of(self, package: &'static str) -> Self {
        Self { package, ..self }
    }

    fn data(&self) -> Writer {
        let mut data = Writer::for_interface(INTERFACE);
        let own = rikka_android_binder::Caller::own();
        data.sized(|data| {
            data.i32(own.process);
            data.i32(own.user as i32);
            data.i32(0);
            data.optional_string(Some(self.package));
            data.optional_string(None);
            data.binder(None);
            data.i32(-1);
            data.i32(0);
        });
        data
    }

    fn ask(&self, code: u32, data: Writer) -> Result<Reader> {
        let mut answer = self.provider.call(code, data)?;
        let start = answer.position();
        let status = answer.i32()?;
        if (NOT_FOUND..=LAST_OF_DATABASES).contains(&status) {
            let message = answer.optional_string()?.unwrap_or_default();
            return Err(Error::service_specific(status, message));
        }
        answer.seek(start)?;
        answer.status()?;
        Ok(answer)
    }

    /// The type of what is at an address, by its MIME name.
    pub fn kind(&self, address: &Uri) -> Result<Option<String>> {
        let mut data = self.data();
        address.write(&mut data);
        self.ask(call::GET_TYPE, data)?.optional_string()
    }

    /// Asks what is at an address, with arguments for providers that expect
    /// some.
    pub fn query(
        &self,
        address: &Uri,
        columns: &[&str],
        arguments: &[&str],
    ) -> Result<Option<Table>> {
        let given = (!arguments.is_empty()).then(|| {
            let arguments = arguments.iter().map(|&argument| argument.to_owned());
            Bundle::new().with(ARGUMENTS, Variant::Texts(arguments.collect()))
        });
        let mut data = self.data();
        address.write(&mut data);
        data.list(columns, |data, column| data.string(column));
        Extras::write(&given, &mut data);
        data.binder(Some(&Binder::new(Unmoved)));
        data.binder(None);
        let mut answer = self.ask(call::QUERY, data)?;
        answer.optional(cursor::read)
    }

    /// Has the provider do something it alone has a name for.
    pub fn call(
        &self,
        authority: &str,
        method: &str,
        argument: Option<&str>,
        extras: Option<Bundle>,
    ) -> Result<Option<Bundle>> {
        let mut data = self.data();
        data.string(authority);
        data.string(method);
        data.optional_string(argument);
        Extras::write(&extras, &mut data);
        Extras::read(&mut self.ask(call::CALL, data)?)
    }

    /// Whether a user may do something with what is at an address, as the
    /// provider sees it.
    pub fn allows(&self, address: &Uri, user: u32, modes: i32) -> Result<bool> {
        const GRANTED: i32 = 0;
        let mut data = self.data();
        address.write(&mut data);
        data.i32(user as i32);
        data.i32(modes);
        Ok(self.ask(call::CHECK_URI_PERMISSION, data)?.i32()? == GRANTED)
    }

    /// Opens what is at an address.
    pub fn open(&self, address: &Uri, mode: &str) -> Result<Option<OwnedFd>> {
        let mut data = self.data();
        address.write(&mut data);
        data.string(mode);
        data.binder(None);
        let mut answer = self.ask(call::OPEN_FILE, data)?;
        let file = answer.optional(ParcelFile::read)?;
        Ok(file.map(|file| file.0))
    }
}
