mod contents;
mod definitions;
mod garment;
mod index;
mod report;
mod structure;

pub use report::{Place, Problem, Problems, Report};

pub(crate) use index::Index;

use crate::document::Document;
use crate::error::{Error, Result};

impl Document {
    /// Everything that keeps the document from being saved. Shapes that are merely bad, such
    /// as holes, are not listed.
    #[must_use]
    pub fn validate(&self) -> Report {
        let mut report = self.validate_definitions();
        contents::check(self, &mut report);
        report
    }

    fn validate_definitions(&self) -> Report {
        let mut report = Report::default();
        structure::check(self, &Index::new(self), &mut report);
        definitions::check(self, &mut report);
        report
    }

    pub(crate) fn require_valid(&self) -> Result<()> {
        accepted(self.validate())
    }

    pub(crate) fn require_sound_definitions(&self) -> Result<()> {
        accepted(self.validate_definitions())
    }

    pub(crate) fn require_sound_contents(&self) -> Result<()> {
        let mut report = Report::default();
        contents::check(self, &mut report);
        accepted(report)
    }
}

fn accepted(report: Report) -> Result<()> {
    match report.is_empty() {
        true => Ok(()),
        false => Err(Error::Invalid(report)),
    }
}
