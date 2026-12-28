use std::io::{self, Read as _, Write as _};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

const SERVERS: &str = "/etc/resolv.conf";
const PORT: u16 = 53;
const PATIENCE: Duration = Duration::from_secs(5);
const LONGEST_MESSAGE: usize = u16::MAX as usize;

/// Hands a message a program has made itself to the servers of the host, and
/// returns what they answer.
pub(crate) fn send(message: &str) -> io::Result<Vec<u8>> {
    let message = STANDARD.decode(message).map_err(io::Error::other)?;
    let mut last = io::Error::from_raw_os_error(libc::ENETUNREACH);
    for server in servers() {
        match ask(SocketAddr::new(server, PORT), &message) {
            Ok(answer) => return Ok(answer),
            Err(error) => last = error,
        }
    }
    Err(last)
}

/// The servers the host asks for names.
pub fn servers() -> Vec<IpAddr> {
    let text = std::fs::read_to_string(SERVERS).unwrap_or_default();
    let named = text
        .lines()
        .filter_map(|line| line.trim().strip_prefix("nameserver"));
    let known: Vec<_> = named
        .filter_map(|server| server.trim().parse().ok())
        .collect();
    match known.is_empty() {
        true => vec![Ipv4Addr::LOCALHOST.into()],
        false => known,
    }
}

fn ask(server: SocketAddr, message: &[u8]) -> io::Result<Vec<u8>> {
    const IDENTITY: std::ops::Range<usize> = 0..2;
    const FLAGS: usize = 2;
    const TRUNCATED: u8 = 1 << 1;
    let any: SocketAddr = match server.is_ipv4() {
        true => ([0, 0, 0, 0], 0).into(),
        false => ([0_u16; 8], 0).into(),
    };
    let socket = UdpSocket::bind(any)?;
    socket.set_read_timeout(Some(PATIENCE))?;
    socket.connect(server)?;
    socket.send(message)?;
    let mut answer = vec![0; LONGEST_MESSAGE];
    loop {
        let len = socket.recv(&mut answer)?;
        if answer[..len].get(IDENTITY) == message.get(IDENTITY) {
            answer.truncate(len);
            break;
        }
    }
    match answer.get(FLAGS) {
        Some(flags) if flags & TRUNCATED != 0 => ask_at_length(server, message),
        _ => Ok(answer),
    }
}

fn ask_at_length(server: SocketAddr, message: &[u8]) -> io::Result<Vec<u8>> {
    let mut stream = TcpStream::connect_timeout(&server, PATIENCE)?;
    stream.set_read_timeout(Some(PATIENCE))?;
    let len = u16::try_from(message.len()).map_err(io::Error::other)?;
    stream.write_all(&len.to_be_bytes())?;
    stream.write_all(message)?;
    let mut len = [0; 2];
    stream.read_exact(&mut len)?;
    let mut answer = vec![0; u16::from_be_bytes(len).into()];
    stream.read_exact(&mut answer)?;
    Ok(answer)
}
