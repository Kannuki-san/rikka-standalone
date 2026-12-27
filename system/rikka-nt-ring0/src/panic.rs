use core::panic::PanicInfo;

use rikka_nt_ring0_abi::Call;

use crate::{exports, log, machine};

const MANUALLY_INITIATED_CRASH: u64 = 0xe2;

pub(crate) fn stop(code: u64, parameters: [u64; 4]) -> ! {
    exports::tell_of_crash(code, parameters);
    let [first, second, third, fourth] = parameters;
    machine::ask(Call::Stop, [code, first, second, third, fourth, 0]);
    machine::rest()
}

#[panic_handler]
fn panicked(info: &PanicInfo<'_>) -> ! {
    log!("{info}");
    stop(MANUALLY_INITIATED_CRASH, [0; 4])
}

#[cfg(panic = "unwind")]
#[lang = "eh_personality"]
extern "C" fn personality() {}

#[cfg(panic = "unwind")]
#[unsafe(no_mangle)]
extern "C" fn _Unwind_Resume() -> ! {
    stop(MANUALLY_INITIATED_CRASH, [0; 4])
}
