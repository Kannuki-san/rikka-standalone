const FEW: usize = 10;
const MORE: usize = 30;

/// How far the person unfolded a list of threads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Extent {
    #[default]
    Few,
    More,
}

impl Extent {
    fn room(self) -> usize {
        match self {
            Extent::Few => FEW,
            Extent::More => MORE,
        }
    }
}

/// The rows of a list that are shown, in list order, and how many are not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Excerpt {
    shown: Vec<usize>,
    hidden: usize,
}

impl Excerpt {
    /// Takes the first rows `extent` has room for, and every later row that `is_kept`: one
    /// that is open, at work or waiting for the person never hides behind the limit.
    #[must_use]
    pub fn of(count: usize, extent: Extent, is_kept: impl Fn(usize) -> bool) -> Excerpt {
        let shown: Vec<usize> = (0..count)
            .filter(|row| *row < extent.room() || is_kept(*row))
            .collect();
        Excerpt {
            hidden: count - shown.len(),
            shown,
        }
    }

    #[must_use]
    pub fn shown(&self) -> &[usize] {
        &self.shown
    }

    #[must_use]
    pub fn hidden(&self) -> usize {
        self.hidden
    }
}
