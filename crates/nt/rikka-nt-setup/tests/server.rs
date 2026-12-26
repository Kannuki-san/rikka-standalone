use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fault {
    None,
    Missing,
    Whole,
    BreaksOff,
}

pub(crate) struct Server {
    pub(crate) address: String,
}

fn range(stream: &TcpStream) -> Option<(usize, usize)> {
    let mut range = None;
    for line in BufReader::new(stream).lines() {
        let line = line.ok()?.to_lowercase();
        if line.is_empty() {
            return range;
        }
        if let Some(bytes) = line.strip_prefix("range: bytes=") {
            let (first, last) = bytes.split_once('-')?;
            range = Some((first.parse().ok()?, last.parse().ok()?));
        }
    }
    None
}

impl Server {
    pub(crate) fn start(file: Vec<u8>, fault: Fault) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port is free");
        let address = listener.local_addr().expect("the socket has an address");
        let answers = AtomicUsize::new(0);
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let asked = range(&stream);
                let (head, body) = match (fault, asked) {
                    (Fault::Missing, _) => ("404 Not Found".to_owned(), &[][..]),
                    (Fault::Whole, _) | (_, None) => ("200 OK".to_owned(), &file[..]),
                    (_, Some((first, last))) => {
                        let len = file.len();
                        let head = format!(
                            "206 Partial Content\r\nContent-Range: bytes {first}-{last}/{len}"
                        );
                        (head, &file[first..=last])
                    }
                };
                let is_broken = fault == Fault::BreaksOff
                    && answers.fetch_add(1, Ordering::Relaxed).is_multiple_of(2);
                let shown = if is_broken {
                    body.len() / 2
                } else {
                    body.len()
                };
                let len = body.len();
                let head = format!(
                    "HTTP/1.1 {head}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
                );
                let _ = stream
                    .write_all(head.as_bytes())
                    .and_then(|()| stream.write_all(&body[..shown]));
            }
        });
        Self {
            address: format!("http://{address}/windows.esd"),
        }
    }
}
