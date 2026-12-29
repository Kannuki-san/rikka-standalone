use rikka_nix::{Document, Result};

const TAILNET_UDP: &str = "networking.firewall.interfaces.tailscale0.allowedUDPPorts";
const UDP: &str = "networking.firewall.allowedUDPPorts";

/// Who the remote desktop's settings let in, and on which UDP port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exposure {
    pub enabled: bool,
    pub port: i64,
    pub tailscale: bool,
    pub network: bool,
}

/// How the declared firewall stands to an [`Exposure`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Firewall {
    /// It opens exactly what is needed.
    Settled,
    /// It will once the edited configuration is applied.
    Waiting,
    /// It keeps out viewers the settings let in.
    Blocked,
    /// It leaves the port open to more than the settings let in.
    Lingering,
}

impl Exposure {
    #[must_use]
    pub fn firewall(self, saved: &Document, edited: &Document) -> Firewall {
        match (self.divergence(edited), self.divergence(saved)) {
            (Some(divergence), _) => divergence,
            (None, Some(_)) => Firewall::Waiting,
            (None, None) => Firewall::Settled,
        }
    }

    /// Declares what this exposure needs and withdraws what `previous` needed.
    pub fn align(self, previous: Exposure, document: &mut Document) -> Result<()> {
        for (ports, needed) in self.openings() {
            if previous.port != self.port {
                document.exclude(ports, previous.port)?;
            }
            match needed {
                true => document.include(ports, self.port)?,
                false => document.exclude(ports, self.port)?,
            }
        }
        Ok(())
    }

    fn divergence(self, document: &Document) -> Option<Firewall> {
        let openings = self
            .openings()
            .map(|(ports, needed)| (needed, opens(document, ports, self.port)));
        if openings.contains(&(true, false)) {
            return Some(Firewall::Blocked);
        }
        openings
            .contains(&(false, true))
            .then_some(Firewall::Lingering)
    }

    fn openings(self) -> [(&'static str, bool); 2] {
        [
            (TAILNET_UDP, self.enabled && self.tailscale),
            (UDP, self.enabled && self.network),
        ]
    }
}

fn opens(document: &Document, ports: &str, port: i64) -> bool {
    document
        .get::<Vec<i64>>(ports)
        .ok()
        .flatten()
        .is_some_and(|open| open.contains(&port))
}
