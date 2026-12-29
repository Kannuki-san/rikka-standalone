use std::io;

/// Why a call failed, as Android tells it across processes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Exception {
    Security = -1,
    BadParcelable = -2,
    IllegalArgument = -3,
    NullPointer = -4,
    IllegalState = -5,
    NetworkMainThread = -6,
    UnsupportedOperation = -7,
    ServiceSpecific = -8,
    Parcelable = -9,
}

impl Exception {
    pub(crate) fn from_code(code: i32) -> Option<Self> {
        const ALL: [Exception; 9] = [
            Exception::Security,
            Exception::BadParcelable,
            Exception::IllegalArgument,
            Exception::NullPointer,
            Exception::IllegalState,
            Exception::NetworkMainThread,
            Exception::UnsupportedOperation,
            Exception::ServiceSpecific,
            Exception::Parcelable,
        ];
        ALL.into_iter().find(|exception| *exception as i32 == code)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The other side answered with an exception.
    #[error("{exception:?} exception: {message}")]
    Exception {
        exception: Exception,
        /// What a service means by a service-specific exception.
        code: i32,
        message: String,
    },
    /// The other side has gone.
    #[error("object is dead")]
    Dead,
    /// The kernel or the other side did not take the call.
    #[error("transaction failed with status {0}")]
    Status(i32),
    /// The object does not know the transaction.
    #[error("unknown transaction {0}")]
    UnknownTransaction(u32),
    #[error("parcel ends early or has other contents")]
    Parcel,
    #[error("binder driver refused")]
    Driver(#[from] io::Error),
}

impl Error {
    /// An exception to answer with.
    pub fn exception(exception: Exception, message: impl Into<String>) -> Self {
        Self::Exception {
            exception,
            code: 0,
            message: message.into(),
        }
    }

    /// What a method answers that nobody wrote.
    #[must_use]
    pub fn unanswered(interface: &str, method: &str) -> Self {
        Self::exception(
            Exception::UnsupportedOperation,
            format!("{interface}.{method} is not supported"),
        )
    }

    /// An exception whose number the service itself gives a meaning.
    pub fn service_specific(code: i32, message: impl Into<String>) -> Self {
        Self::Exception {
            exception: Exception::ServiceSpecific,
            code,
            message: message.into(),
        }
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
