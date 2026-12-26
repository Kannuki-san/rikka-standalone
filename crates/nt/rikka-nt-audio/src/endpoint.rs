use rikka_nt_com::{Guid, Outcome};
use rikka_sound::{Node, NodeKind, Snapshot};

use crate::engine;
use crate::format::Format;

const DEFAULT_RATE: u32 = 48_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
    Render,
    Capture,
}

impl Direction {
    pub(crate) const BOTH: [Self; 2] = [Self::Render, Self::Capture];

    pub(crate) fn from_flow(flow: u32) -> Option<Self> {
        match flow {
            0 => Some(Self::Render),
            1 => Some(Self::Capture),
            _ => None,
        }
    }

    pub(crate) fn flow(self) -> u32 {
        match self {
            Self::Render => 0,
            Self::Capture => 1,
        }
    }

    pub(crate) fn kind(self) -> NodeKind {
        match self {
            Self::Render => NodeKind::Sink,
            Self::Capture => NodeKind::Source,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Endpoint {
    pub(crate) node: u32,
    pub(crate) name: String,
    pub(crate) title: String,
    pub(crate) detail: Option<String>,
    pub(crate) direction: Direction,
    pub(crate) mixing: Format,
}

fn identifier_of(name: &str) -> Guid {
    const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;
    const BASIS: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    let hash = name.bytes().fold(BASIS, |hash, byte| {
        (hash ^ u128::from(byte)).wrapping_mul(PRIME)
    });
    Guid(hash.to_le_bytes())
}

impl Endpoint {
    fn new(snapshot: &Snapshot, node: &Node, direction: Direction) -> Self {
        const FEWEST: usize = 2;
        const MOST: usize = 8;
        let known = node.format.map_or(0, |format| format.channels as usize);
        let count = known.max(node.volume.channels().len());
        let channels = count.clamp(FEWEST, MOST) as u16;
        let rate = Some(snapshot.graph.rate).filter(|rate| *rate != 0);
        Self {
            node: node.id,
            name: node.name.clone(),
            title: node.title.clone(),
            detail: node.detail.clone(),
            direction,
            mixing: Format::mixing(rate.unwrap_or(DEFAULT_RATE), channels),
        }
    }

    pub(crate) fn guid(&self) -> Guid {
        identifier_of(&self.name)
    }

    pub(crate) fn id(&self) -> String {
        let flow = self.direction.flow();
        format!("{{0.0.{flow}.00000000}}.{{{}}}", self.guid())
    }

    pub(crate) fn all(direction: Direction) -> Outcome<Vec<Self>> {
        engine::look(|snapshot| {
            snapshot
                .nodes_of_kind(direction.kind())
                .map(|node| Self::new(snapshot, node, direction))
                .collect()
        })
    }

    pub(crate) fn default(direction: Direction) -> Outcome<Option<Self>> {
        engine::look(|snapshot| {
            snapshot
                .default_node(direction.kind())
                .map(|node| Self::new(snapshot, node, direction))
        })
    }

    pub(crate) fn find(id: &str) -> Outcome<Option<Self>> {
        for direction in Direction::BOTH {
            let found = Self::all(direction)?
                .into_iter()
                .find(|endpoint| id.to_ascii_lowercase().contains(&endpoint.id()));
            if found.is_some() {
                return Ok(found);
            }
        }
        Ok(None)
    }
}
