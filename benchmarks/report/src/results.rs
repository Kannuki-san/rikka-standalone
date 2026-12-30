use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::machine::Machine;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Results {
    pub suite: String,
    pub recorded: String,
    pub machine: Machine,
    pub versions: BTreeMap<String, String>,
    pub cases: Vec<Case>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Case {
    pub id: String,
    pub unit: Unit,
    pub measured: Vec<Measured>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Measured {
    pub engine: String,
    pub value: f64,
    pub low: f64,
    pub high: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Unit {
    Nanoseconds,
    Bytes,
    FramesPerSecond,
}

impl Unit {
    pub(crate) fn is_better(self, value: f64, than: f64) -> bool {
        match self {
            Self::Nanoseconds | Self::Bytes => value < than,
            Self::FramesPerSecond => value > than,
        }
    }
}

impl Case {
    pub(crate) fn best(&self) -> Option<&Measured> {
        self.measured.iter().reduce(
            |best, one| match self.unit.is_better(one.value, best.value) {
                true => one,
                false => best,
            },
        )
    }

    pub(crate) fn largest(&self) -> f64 {
        self.measured
            .iter()
            .map(|one| one.high.max(one.value))
            .fold(0.0, f64::max)
    }
}

impl Results {
    pub(crate) fn read(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).map_err(Error::file(path))?;
        serde_json::from_slice(&bytes).map_err(|source| Error::Json {
            path: path.to_owned(),
            source,
        })
    }

    pub(crate) fn write(&self, path: &Path) -> Result<()> {
        let mut json = serde_json::to_vec_pretty(self).map_err(|source| Error::Json {
            path: path.to_owned(),
            source,
        })?;
        json.push(b'\n');
        std::fs::write(path, json).map_err(Error::file(path))
    }
}
