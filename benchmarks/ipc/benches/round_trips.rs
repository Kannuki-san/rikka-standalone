use std::hint::black_box;
use std::process::ExitCode;

use bench_report::{BatchSize, Comparison, Mode, Result, Suite};
use ipc_bench::{DBus, Seam, Socket, Transport, payload};

const PAYLOADS: [(&str, usize); 3] = [("16-bytes", 16), ("4-kib", 4096), ("64-kib", 65536)];
const PIPELINED: usize = 32;

fn main() -> ExitCode {
    Suite::run("ipc", |suite| {
        for (name, bytes) in PAYLOADS {
            let text = payload(bytes);
            suite.compare(&format!("round-trip/{name}"), Mode::Repeated, |case| {
                round_trip::<Seam>(case, &text)?;
                round_trip::<DBus>(case, &text)?;
                round_trip::<Socket>(case, &text)
            })?;
        }
        let text = payload(PAYLOADS[0].1);
        suite.compare("pipelined/32-calls", Mode::Repeated, |case| {
            pipelined::<Seam>(case, &text)?;
            pipelined::<DBus>(case, &text)?;
            pipelined::<Socket>(case, &text)
        })?;
        suite.compare("connect", Mode::Repeated, |case| {
            connect::<Seam>(case)?;
            connect::<DBus>(case)?;
            connect::<Socket>(case)
        })
    })
}

fn round_trip<T: Transport>(case: &mut Comparison<'_>, text: &str) -> Result<()> {
    let server = T::serve();
    let mut transport = T::connect(&server);
    case.engine(T::NAME, |bencher| {
        bencher.iter(|| transport.echo(black_box(text)));
    })
}

fn pipelined<T: Transport>(case: &mut Comparison<'_>, text: &str) -> Result<()> {
    let server = T::serve();
    let mut transport = T::connect(&server);
    case.engine(T::NAME, |bencher| {
        bencher.iter(|| transport.echo_many(black_box(text), PIPELINED));
    })
}

fn connect<T: Transport>(case: &mut Comparison<'_>) -> Result<()> {
    let server = T::serve();
    case.engine(T::NAME, |bencher| {
        bencher.iter_batched(|| (), |()| T::connect(&server), BatchSize::PerIteration);
    })
}
