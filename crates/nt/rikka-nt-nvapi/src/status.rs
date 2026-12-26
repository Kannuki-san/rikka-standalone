use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::Outcome;
use rikka_nvml::NvmlError;

macro_rules! statuses {
    ($($name:ident = $number:literal $text:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(i32)]
        pub(crate) enum Status {
            $($name = $number,)*
        }

        impl Status {
            pub(crate) fn name_of(number: i32) -> Option<&'static str> {
                match number {
                    $($number => Some($text),)*
                    _ => None,
                }
            }
        }
    };
}

statuses! {
    Ok = 0 "NVAPI_OK",
    Error = -1 "NVAPI_ERROR",
    NoImplementation = -3 "NVAPI_NO_IMPLEMENTATION",
    ApiNotInitialized = -4 "NVAPI_API_NOT_INITIALIZED",
    InvalidArgument = -5 "NVAPI_INVALID_ARGUMENT",
    NvidiaDeviceNotFound = -6 "NVAPI_NVIDIA_DEVICE_NOT_FOUND",
    EndEnumeration = -7 "NVAPI_END_ENUMERATION",
    InvalidHandle = -8 "NVAPI_INVALID_HANDLE",
    IncompatibleStructVersion = -9 "NVAPI_INCOMPATIBLE_STRUCT_VERSION",
    ExpectedLogicalGpuHandle = -100 "NVAPI_EXPECTED_LOGICAL_GPU_HANDLE",
    ExpectedPhysicalGpuHandle = -101 "NVAPI_EXPECTED_PHYSICAL_GPU_HANDLE",
    ExpectedDisplayHandle = -102 "NVAPI_EXPECTED_DISPLAY_HANDLE",
    NotSupported = -104 "NVAPI_NOT_SUPPORTED",
    DataNotFound = -121 "NVAPI_DATA_NOT_FOUND",
    SettingNotFound = -160 "NVAPI_SETTING_NOT_FOUND",
    ProfileNotFound = -163 "NVAPI_PROFILE_NOT_FOUND",
    ProfileNameInUse = -164 "NVAPI_PROFILE_NAME_IN_USE",
    ProfileNameEmpty = -165 "NVAPI_PROFILE_NAME_EMPTY",
    ExecutableNotFound = -166 "NVAPI_EXECUTABLE_NOT_FOUND",
    ExecutableAlreadyInUse = -167 "NVAPI_EXECUTABLE_ALREADY_IN_USE",
    InsufficientBuffer = -174 "NVAPI_INSUFFICIENT_BUFFER",
    InvalidDisplayId = -187 "NVAPI_INVALID_DISPLAY_ID",
}

pub(crate) type Answer = Result<(), Status>;

impl From<Answer> for Status {
    fn from(answer: Answer) -> Self {
        answer.err().unwrap_or(Self::Ok)
    }
}

impl From<NtStatus> for Status {
    fn from(_status: NtStatus) -> Self {
        Self::InvalidArgument
    }
}

impl From<NvmlError> for Status {
    fn from(error: NvmlError) -> Self {
        tracing::debug!(%error, "question to the driver failed");
        match error {
            NvmlError::NotSupported => Self::NotSupported,
            NvmlError::FailedToLoadSymbol(_) => Self::NoImplementation,
            _ => Self::Error,
        }
    }
}

impl Outcome for Status {
    fn into_raw(self) -> u64 {
        (self as i32 as u32).into()
    }

    fn unreadable(status: NtStatus) -> Self {
        status.into()
    }
}
