use std::sync::Arc;

use rikka_nt_abi::NtStatus;

use super::remote::{Remote, Syntax};
use super::{LET_IN, SERVICE_READY, SESSION_OF_PERSON, word_at};
use crate::logon::log_on;
use crate::objects::{Event, Name, Object};
use crate::process::Process;
use crate::session::{Session, run_part};
use crate::user_calls::UserCalls;

const SESSION_NEWS: Syntax = Syntax {
    id: [
        0xb5, 0x6d, 0xac, 0xc9, 0xb7, 0x82, 0x55, 0x4e, 0xae, 0x8a, 0xe4, 0x64, 0xed, 0x7b, 0x42,
        0x77,
    ],
    version: 1,
};

const SERVICE: &str = "6d726574-7273-0076-0000-000000000000";

mod news {
    pub(super) const CREATED: u32 = 1;
    pub(super) const LOGGED_ON: u32 = 4;
    pub(super) const SHELL_STARTS: u32 = 13;
}

pub(super) fn let_in() -> u32 {
    let done = tell_of_logon();
    if let Err(status) = done {
        tracing::error!(%status, "failed to let person into session");
    }
    let namespace = &Session::current().namespace;
    let opened = namespace.open(&Name::absolute(LET_IN));
    if let Err(status) = opened.and_then(|event| event.expect::<Event>()?.set().map(drop)) {
        tracing::error!(%status, "failed to open session");
    }
    done.err().unwrap_or(NtStatus::SUCCESS).0
}

fn tell_of_logon() -> Result<(), NtStatus> {
    let session = Session::current();
    session.logon.ensure(|| run_part(None, Some(log_on)));
    let person = session
        .logon
        .token()
        .ok_or(NtStatus::NO_SUCH_LOGON_SESSION)?;
    session.parts.wait_for_signal(SERVICE_READY)?;
    let calls = UserCalls::new()?;
    let service = Remote::find(&calls, SESSION_NEWS, SERVICE)?;
    let tell = |procedure: u32, arguments: &[u32]| {
        let arguments: Vec<u8> = arguments
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let answer = service.call(procedure, &arguments)?;
        match word_at(&answer, answer.len().saturating_sub(size_of::<u32>())) {
            0 => Ok(()),
            error => {
                tracing::debug!(procedure, error, "service refused news of session");
                Err(NtStatus::UNSUCCESSFUL)
            }
        }
    };
    tell(news::CREATED, &[SESSION_OF_PERSON, 0])?;
    let stations = calls.load("winsta.dll")?;
    if calls.call(stations, "_WinStationWaitForConnect", &[])? as u8 == 0 {
        return Err(NtStatus::UNSUCCESSFUL);
    }
    as_person(person, || {
        const NO_VARIABLES: u32 = 0;
        const LEN: u32 = 2;
        tell(
            news::LOGGED_ON,
            &[SESSION_OF_PERSON, 0, 0, LEN, LEN, NO_VARIABLES],
        )
    })?;
    tell(news::SHELL_STARTS, &[SESSION_OF_PERSON])?;
    calls.call(stations, "WinStationReportLoggedOnCompleted", &[])?;
    Ok(())
}

fn as_person<T>(person: Arc<Object>, act: impl FnOnce() -> T) -> T {
    let thread = Process::current().threads.current().ok();
    let act_for = |token| {
        if let Some(thread) = &thread {
            thread.impersonate(token);
        }
    };
    act_for(Some(person));
    let done = act();
    act_for(None);
    done
}
