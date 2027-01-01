use std::sync::Arc;

use rikka_ui::{Label, MaterialSymbol};
use rikka_weather::{Day, Report, State, Temperature};
use shell_feeds::{describe, symbol};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Forecast {
    report: Arc<Report>,
    place: String,
}

impl Forecast {
    #[must_use]
    pub(super) fn from_state(state: &State) -> Option<Forecast> {
        let report = state.report.clone()?;
        let place = state.place.as_ref().unwrap_or(&report.place).name.clone();
        Some(Forecast { report, place })
    }

    #[must_use]
    pub(crate) fn report(&self) -> &Report {
        &self.report
    }

    #[must_use]
    pub(crate) fn place(&self) -> Option<&str> {
        Some(self.place.as_str()).filter(|place| !place.is_empty())
    }

    #[must_use]
    pub(crate) fn now(&self) -> Temperature {
        self.report.now.temperature
    }

    #[must_use]
    pub(crate) fn today(&self) -> Option<&Day> {
        self.report.today()
    }

    #[must_use]
    pub(crate) fn symbol(&self) -> MaterialSymbol {
        symbol(self.report.now.condition, self.report.now.daytime)
    }

    #[must_use]
    pub(crate) fn describe(&self) -> Label {
        describe(self.report.now.condition)
    }
}
