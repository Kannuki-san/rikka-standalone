use rikka_nt_abi::{Handle, NtStatus};

use crate::cpu::{Entry, Frame, User};

/// What most system calls of the kernel return.
pub type Reply = Result<NtStatus, NtStatus>;

/// A call that did what it was asked.
pub const DONE: Reply = Ok(NtStatus::SUCCESS);

/// A value a system call receives in a register or on the stack.
pub trait Argument: Sized {
    /// How many words of 32 bits it takes on the stack of code that has only
    /// those.
    const COMPAT_WORDS: usize = 1;

    fn from_raw(raw: u64) -> Self;
}

/// A number of 64 bits for all programs, unlike others, which may be as wide
/// as a pointer.
#[derive(Clone, Copy, Debug)]
pub struct Long(pub u64);

impl Argument for Long {
    const COMPAT_WORDS: usize = 2;

    fn from_raw(raw: u64) -> Self {
        Self(raw)
    }
}

fn read<A: Argument>(frame: &Frame, index: &mut usize) -> Result<A, NtStatus> {
    let mut raw = frame.argument(*index)?;
    *index += 1;
    if frame.is_compat() && A::COMPAT_WORDS == 2 {
        raw |= frame.argument(*index)? << 32;
        *index += 1;
    }
    Ok(A::from_raw(raw))
}

/// A value a system call returns in `rax`.
pub trait Outcome {
    fn into_raw(self) -> u64;
    /// What the call returns when its arguments could not be read.
    fn unreadable(status: NtStatus) -> Self;
}

macro_rules! integers {
    ($($type:ty),*) => {
        $(
            impl Argument for $type {
                fn from_raw(raw: u64) -> Self {
                    raw as Self
                }
            }

            impl Outcome for $type {
                fn into_raw(self) -> u64 {
                    self as u64
                }

                fn unreadable(_status: NtStatus) -> Self {
                    0
                }
            }
        )*
    };
}

integers!(u8, u16, u32, u64, usize, i16, i32, i64);

impl Argument for bool {
    fn from_raw(raw: u64) -> Self {
        raw as u32 != 0
    }
}

impl Outcome for bool {
    fn into_raw(self) -> u64 {
        self.into()
    }

    fn unreadable(_status: NtStatus) -> Self {
        false
    }
}

impl Argument for f32 {
    fn from_raw(raw: u64) -> Self {
        Self::from_bits(raw as u32)
    }
}

impl Outcome for () {
    fn into_raw(self) -> u64 {
        0
    }

    fn unreadable(_status: NtStatus) -> Self {}
}

impl Outcome for Reply {
    fn into_raw(self) -> u64 {
        match self {
            Ok(status) | Err(status) => status.0.into(),
        }
    }

    fn unreadable(status: NtStatus) -> Self {
        Err(status)
    }
}

impl Argument for Handle {
    fn from_raw(raw: u64) -> Self {
        Self(raw)
    }
}

impl<T> Argument for User<T> {
    fn from_raw(raw: u64) -> Self {
        Self::new(raw)
    }
}

/// A `BOOLEAN`, of which only the lowest byte counts.
#[derive(Clone, Copy, Debug)]
pub struct Flag(pub bool);

impl Argument for Flag {
    fn from_raw(raw: u64) -> Self {
        Self(raw as u8 != 0)
    }
}

/// A function that answers a system call.
///
/// Its parameters are read from where the calling convention puts them.
pub trait Service<Signature>: Copy + 'static {
    #[doc(hidden)]
    fn answer(self, frame: &mut Frame) -> u64;

    /// The entry that calls this function, which has no state of its own.
    fn entry(self) -> Entry {
        const { assert!(size_of::<Self>() == 0) };
        Entry(enter::<Self, Signature>)
    }

    /// The entry for callers that follow the convention of C, who take the
    /// arguments off the stack of 32 bits themselves.
    fn c_entry(self) -> Entry {
        const { assert!(size_of::<Self>() == 0) };
        Entry(enter_from_c::<Self, Signature>)
    }
}

unsafe extern "sysv64" fn enter<S: Service<Signature>, Signature>(frame: &mut Frame) -> u64 {
    let service = unsafe { std::mem::transmute_copy::<(), S>(&()) };
    service.answer(frame)
}

unsafe extern "sysv64" fn enter_from_c<S: Service<Signature>, Signature>(frame: &mut Frame) -> u64 {
    let arguments = frame.rsp;
    let answer = unsafe { enter::<S, Signature>(frame) };
    frame.rsp = arguments;
    answer
}

macro_rules! services {
    ($($argument:ident)*) => {
        impl<F, Returned, $($argument),*> Service<(Returned, $($argument,)*)> for F
        where
            F: Fn($($argument),*) -> Returned + Copy + 'static,
            Returned: Outcome,
            $($argument: Argument,)*
        {
            #[allow(unused_variables, unused_mut, unused_assignments, non_snake_case)]
            fn answer(self, frame: &mut Frame) -> u64 {
                let mut index = 0;
                $(
                    let $argument = match read::<$argument>(frame, &mut index) {
                        Ok(argument) => argument,
                        Err(status) => return Returned::unreadable(status).into_raw(),
                    };
                )*
                let answer = self($($argument),*).into_raw();
                frame.drop_arguments(index);
                answer
            }
        }
    };
}

services!();
services!(A);
services!(A B);
services!(A B C);
services!(A B C D);
services!(A B C D E);
services!(A B C D E G);
services!(A B C D E G H);
services!(A B C D E G H I);
services!(A B C D E G H I J);
services!(A B C D E G H I J K);
services!(A B C D E G H I J K L);
services!(A B C D E G H I J K L M);
services!(A B C D E G H I J K L M N);
services!(A B C D E G H I J K L M N O);
services!(A B C D E G H I J K L M N O P);
services!(A B C D E G H I J K L M N O P Q);
services!(A B C D E G H I J K L M N O P Q R);
