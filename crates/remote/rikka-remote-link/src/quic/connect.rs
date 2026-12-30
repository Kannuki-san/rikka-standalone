use std::net::SocketAddr;
use std::time::Duration;

use quinn::{Connection, Endpoint};
use tokio::task::JoinSet;

use super::{Pin, SERVER_NAME, Trust, client_config};
use crate::error::LinkError;

const HEAD_START: Duration = Duration::from_millis(250);

/// Connects to the one of a server's `addresses` that answers first and returns the pin it showed.
///
/// Each address gets a short head start over the next one, so that one nobody answers at does not
/// hold up the others. A server whose pin is not the `expected` one ends the search.
pub async fn connect(
    endpoint: &Endpoint,
    addresses: impl IntoIterator<Item = SocketAddr>,
    expected: Option<Pin>,
) -> Result<(Connection, Option<Pin>), LinkError> {
    let mut attempts = JoinSet::new();
    let mut head_start = Duration::ZERO;
    for address in addresses {
        attempts.spawn(attempt(endpoint.clone(), address, expected, head_start));
        head_start += HEAD_START;
    }
    let mut failure = LinkError::NoAddress;
    while let Some(attempted) = attempts.join_next().await {
        match attempted {
            Ok(Ok(connected)) => return Ok(connected),
            Ok(Err(changed @ LinkError::PinChanged(_))) => return Err(changed),
            Ok(Err(error)) => failure = error,
            Err(error) => tracing::warn!("connecting to an address failed: {error}"),
        }
    }
    Err(failure)
}

async fn attempt(
    endpoint: Endpoint,
    address: SocketAddr,
    expected: Option<Pin>,
    head_start: Duration,
) -> Result<(Connection, Option<Pin>), LinkError> {
    tokio::time::sleep(head_start).await;
    let trust = expected.map_or_else(Trust::first_use, Trust::pinned);
    let connecting = endpoint.connect_with(client_config(&trust)?, address, SERVER_NAME)?;
    match (connecting.await, trust.seen()) {
        (Ok(connection), seen) => Ok((connection, seen)),
        (Err(_), Some(seen)) if trust.mismatched() => Err(LinkError::PinChanged(seen)),
        (Err(error), _) => Err(error.into()),
    }
}
