use std::collections::BTreeMap;

use nix_sources::{Buildable, Error, Result};
use nixpkgs_search::Cancel;
use rikka_nix::{FlakeKind, LockedRef};

use crate::cancel_guard::CancelGuard;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Build {
    pub(crate) source: String,
    pub(crate) what: Buildable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Origin {
    pub(crate) kind: FlakeKind,
    pub(crate) locked: LockedRef,
}

#[derive(Debug)]
enum State {
    Underway(#[expect(dead_code, reason = "dropping the guard stops the check")] CancelGuard),
    Passed,
    Failed(String),
}

#[derive(Debug)]
struct Check {
    origin: Origin,
    state: State,
}

#[derive(Debug, Default)]
pub(crate) struct Builds(BTreeMap<Build, Check>);

impl Builds {
    pub(crate) fn unchecked(
        &mut self,
        mut wanted: BTreeMap<Build, Origin>,
    ) -> BTreeMap<Build, Origin> {
        self.0
            .retain(|build, check| wanted.get(build) == Some(&check.origin));
        wanted.retain(|build, _| !self.0.contains_key(build));
        wanted
    }

    pub(crate) fn start(&mut self, build: Build, origin: Origin) -> Cancel {
        let mut guard = CancelGuard::default();
        let cancel = guard.renew();
        let state = State::Underway(guard);
        self.0.insert(build, Check { origin, state });
        cancel
    }

    pub(crate) fn finish(&mut self, build: &Build, origin: &Origin, checked: Result<()>) -> bool {
        let awaited = self
            .0
            .get_mut(build)
            .filter(|check| check.origin == *origin && matches!(check.state, State::Underway(_)));
        let (Some(check), state) = (
            awaited,
            match checked {
                Ok(()) => State::Passed,
                Err(Error::Cancelled) => return false,
                Err(error) => State::Failed(error.reason()),
            },
        ) else {
            return false;
        };
        check.state = state;
        true
    }

    pub(crate) fn is_checking(&self) -> bool {
        self.0
            .values()
            .any(|check| matches!(check.state, State::Underway(_)))
    }

    pub(crate) fn problems(&self) -> impl Iterator<Item = (&Build, &str)> {
        self.0
            .iter()
            .filter_map(|(build, check)| match &check.state {
                State::Failed(reason) => Some((build, reason.as_str())),
                State::Underway(_) | State::Passed => None,
            })
    }

    pub(crate) fn allow_apply(&self) -> bool {
        self.0
            .values()
            .all(|check| matches!(check.state, State::Passed))
    }
}
