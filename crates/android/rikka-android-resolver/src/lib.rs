//! Looks names of hosts up for Android's C library, as the service behind its
//! socket `dnsproxyd` does.

mod answer;
mod host;
mod query;

use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::thread;

use crate::answer::Answer;
pub use crate::query::servers;

const THREAD: &str = "rikka-android-names";
const LONGEST_REQUEST: u64 = 100 << 10;
const NOTHING: &str = "^";
/// The network every program uses, as far as names go.
const NETWORK: u32 = 100;

/// Answers what programs ask over a socket from now on.
pub fn serve(socket: UnixListener) -> io::Result<()> {
    thread::Builder::new()
        .name(THREAD.to_owned())
        .spawn(move || {
            for program in socket.incoming() {
                let begun = program.and_then(|program| {
                    thread::Builder::new()
                        .name(THREAD.to_owned())
                        .spawn(move || {
                            if let Err(error) = hear(&program) {
                                tracing::debug!(%error, "program stops asking for names");
                            }
                        })
                });
                if let Err(error) = begun {
                    tracing::warn!(%error, "failed to hear who asks for a name");
                }
            }
        })?;
    Ok(())
}

fn hear(program: &UnixStream) -> io::Result<()> {
    let mut requests = BufReader::new(program.take(LONGEST_REQUEST));
    let mut request = Vec::new();
    requests.read_until(0, &mut request)?;
    let request = String::from_utf8_lossy(&request);
    let answer = answer_to(request.trim_end_matches('\0'));
    let mut program = program;
    program.write_all(&answer.unwrap_or_else(Answer::failed).into_bytes())
}

/// What a request means, or nothing if it is not understood.
fn answer_to(request: &str) -> Option<Answer> {
    let mut words = request.split(' ');
    let given = |word: &str| (word != NOTHING).then(|| word.to_owned());
    match words.next()? {
        "getaddrinfo" => {
            let (name, service) = (given(words.next()?), given(words.next()?));
            let mut number = || words.next()?.parse().ok();
            let hints = host::Hints {
                flags: number()?,
                family: number()?,
                kind: number()?,
                protocol: number()?,
            };
            Some(
                match host::addresses(name.as_deref(), service.as_deref(), &hints) {
                    Ok(found) => Answer::of_addresses(&found),
                    Err(_) => Answer::failed(),
                },
            )
        }
        "gethostbyname" => {
            let _network = words.next()?;
            let (name, family) = (words.next()?, words.next()?.parse().ok()?);
            Some(Answer::of_host(&host::by_name(name, family)?))
        }
        "gethostbyaddr" => {
            let address = words.next()?.parse().ok()?;
            Some(Answer::of_host(&host::by_address(address)?))
        }
        "resnsend" => {
            let _network = words.next()?;
            let _flags = words.next()?;
            Some(Answer::of_query(query::send(words.next()?)))
        }
        "getdnsnetid" => Some(Answer::of_network(NETWORK)),
        other => {
            tracing::warn!(request = other, "program asks for names in an unknown way");
            None
        }
    }
}
