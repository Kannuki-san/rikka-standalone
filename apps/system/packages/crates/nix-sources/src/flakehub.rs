use nixpkgs_search::{Cancel, client_builder};
use rikka_nix::FlakeRef;
use serde::Deserialize;

use crate::error::Result;

const SEARCH: &str = "https://api.flakehub.com/search";
const FLAKES: &str = "https://flakehub.com/f/";
const NEWEST: &str = "*.tar.gz";

/// A flake FlakeHub lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub owner: String,
    pub project: String,
    pub description: String,
    pub reference: FlakeRef,
}

#[derive(Deserialize)]
struct Answer {
    org: String,
    project: String,
    #[serde(default)]
    description: Option<String>,
}

pub fn search_flakehub(text: &str, cancel: &Cancel) -> Result<Vec<Listed>> {
    let answers: Vec<Answer> = client_builder()
        .build()?
        .blocking()
        .get(SEARCH)
        .query(&[("q", text.trim())])
        .cancel_token(cancel.token())
        .send()?
        .error_for_status()?
        .json()?;
    Ok(answers.into_iter().filter_map(listed).collect())
}

fn listed(answer: Answer) -> Option<Listed> {
    let Answer {
        org,
        project,
        description,
    } = answer;
    let reference = FlakeRef::parse(&format!("{FLAKES}{org}/{project}/{NEWEST}")).ok()?;
    Some(Listed {
        owner: org,
        project,
        description: description.unwrap_or_default(),
        reference,
    })
}
