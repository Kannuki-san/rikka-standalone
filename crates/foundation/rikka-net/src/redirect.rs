use reqwest::redirect::{Action, Attempt, Policy};

use crate::reach::Reach;

#[derive(Debug, thiserror::Error)]
#[error("redirected to another origin")]
pub(crate) struct Foreign;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Redirect {
    None,
    Limited(usize),
    /// Follows at most this many redirects and fails with [`Error::ForeignRedirect`] when one leaves
    /// the origin. Redirects drop only the standard credential headers, so requests that carry a
    /// secret in their body or in a header of their own need this.
    ///
    /// [`Error::ForeignRedirect`]: crate::Error::ForeignRedirect
    SameOrigin(usize),
}

impl Redirect {
    pub(crate) fn policy(self, reach: Reach) -> Policy {
        match (self, reach) {
            (Redirect::None, _) => Policy::none(),
            (Redirect::Limited(limit), Reach::Anywhere) => Policy::limited(limit),
            (Redirect::Limited(limit), Reach::Public) => {
                let limited = Policy::limited(limit);
                Policy::custom(move |attempt| admitted(attempt, reach, &limited))
            }
            (Redirect::SameOrigin(limit), _) => {
                let limited = Policy::limited(limit);
                Policy::custom(move |attempt| match leaves_origin(&attempt) {
                    true => attempt.error(Foreign),
                    false => admitted(attempt, reach, &limited),
                })
            }
        }
    }
}

fn admitted(attempt: Attempt<'_>, reach: Reach, limited: &Policy) -> Action {
    match reach.admits(attempt.url()) {
        Ok(()) => limited.redirect(attempt),
        Err(private) => attempt.error(private),
    }
}

fn leaves_origin(attempt: &Attempt<'_>) -> bool {
    attempt
        .previous()
        .last()
        .is_some_and(|previous| previous.origin() != attempt.url().origin())
}

impl Default for Redirect {
    fn default() -> Redirect {
        Redirect::Limited(10)
    }
}
