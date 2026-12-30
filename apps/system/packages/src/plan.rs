use std::collections::BTreeSet;

use nix_sources::{Affected, StagedSources, SystemChange};
use nixpkgs_search::Requirement;
use rikka_app::prelude::*;
use rikka_nix::Sources;
use rikka_widgets::column;

use crate::apps::Apps;
use crate::builds::{Build, Builds};
use crate::configuration::Changes;
use crate::integration::{Integration, Row};
use crate::job::Job;
use crate::manager::Manager;
use crate::mark::Mark;
use crate::package_id::PackageId;
use crate::pane;
use crate::work::Work;

const MAX_LISTED_NAMES: usize = 8;

const SUMMARY_LENGTH: usize = 150;

#[derive(Debug)]
pub(crate) struct Plan {
    installed: BTreeSet<String>,
    included: BTreeSet<String>,
    integration: Integration,
    apps: Apps,
    sources: StagedSources,
    needs_unfree: BTreeSet<PackageId>,
}

impl Plan {
    pub(crate) fn new(login: Option<String>) -> Self {
        Self {
            installed: BTreeSet::new(),
            included: BTreeSet::new(),
            integration: Integration::new(login),
            apps: Apps::default(),
            sources: StagedSources::default(),
            needs_unfree: BTreeSet::new(),
        }
    }

    pub(crate) fn declared(&mut self, installed: impl IntoIterator<Item = String>) {
        let added: Vec<String> = self.included.difference(&self.installed).cloned().collect();
        let removed: Vec<String> = self.installed.difference(&self.included).cloned().collect();

        self.installed = installed.into_iter().collect();
        self.included.clone_from(&self.installed);
        self.included.extend(added);
        for package in removed {
            self.included.remove(&package);
        }
    }

    pub(crate) fn integration(&self) -> &Integration {
        &self.integration
    }

    pub(crate) fn integration_mut(&mut self) -> &mut Integration {
        &mut self.integration
    }

    pub(crate) fn apps(&self) -> &Apps {
        &self.apps
    }

    pub(crate) fn apps_mut(&mut self) -> &mut Apps {
        &mut self.apps
    }

    pub(crate) fn sources(&self) -> &StagedSources {
        &self.sources
    }

    pub(crate) fn sources_mut(&mut self) -> &mut StagedSources {
        &mut self.sources
    }

    pub(crate) fn needs_unfree(&mut self, package: &PackageId) {
        self.needs_unfree.insert(package.clone());
    }

    pub(crate) fn include(&mut self, package: &PackageId) {
        match &package.source {
            Some(source) => self.sources.include(source, &package.attribute),
            None => {
                self.included.insert(package.attribute.clone());
            }
        }
    }

    pub(crate) fn exclude(&mut self, package: &PackageId) {
        match &package.source {
            Some(source) => self.sources.exclude(source, &package.attribute),
            None => {
                self.included.remove(&package.attribute);
            }
        }
    }

    pub(crate) fn revert(&mut self, package: &PackageId) {
        match self.is_installed(package) {
            true => self.include(package),
            false => self.exclude(package),
        }
    }

    pub(crate) fn discard(&mut self) {
        self.included.clone_from(&self.installed);
        self.integration.discard();
        self.apps.discard();
        self.sources.discard();
        self.needs_unfree.clear();
    }

    fn is_installed(&self, package: &PackageId) -> bool {
        match &package.source {
            Some(source) => self.sources.is_installed(source, &package.attribute),
            None => self.installed.contains(&package.attribute),
        }
    }

    fn is_included(&self, package: &PackageId) -> bool {
        match &package.source {
            Some(source) => self.sources.is_included(source, &package.attribute),
            None => self.included.contains(&package.attribute),
        }
    }

    pub(crate) fn mark(&self, package: &PackageId) -> Mark {
        match (self.is_installed(package), self.is_included(package)) {
            (true, true) => Mark::Installed,
            (false, true) => Mark::Adding,
            (true, false) => Mark::Removing,
            (false, false) => Mark::Available,
        }
    }

    pub(crate) fn is_unchanged(&self) -> bool {
        self.installed == self.included
            && self.integration.is_unchanged(&self.included)
            && self.apps.is_unchanged()
            && !self.sources.is_changed()
    }

    pub(crate) fn changes(&self) -> Changes {
        let mut writes = self.integration.writes(&self.included);
        writes.unfree |= self.allows_unfree();
        let sources: Option<Sources> = self.sources.is_changed().then(|| self.sources.written());
        Changes {
            packages: self
                .system_packages()
                .into_iter()
                .map(str::to_owned)
                .collect(),
            sources,
            writes,
            apps: self.apps.clone(),
        }
    }

    fn allows_unfree(&self) -> bool {
        !self.integration.is_unfree_allowed()
            && self
                .needs_unfree
                .iter()
                .any(|package| self.is_included(package))
    }

    fn system_packages(&self) -> Vec<&str> {
        self.included
            .iter()
            .filter(|package| !self.integration.installed(package))
            .map(String::as_str)
            .collect()
    }

    pub(crate) fn nixpkgs(&self) -> Vec<String> {
        self.installed.union(&self.included).cloned().collect()
    }

    pub(crate) fn listed(&self) -> Vec<PackageId> {
        self.nixpkgs()
            .into_iter()
            .map(PackageId::nixpkgs)
            .chain(
                self.sources
                    .packages()
                    .map(|(source, attribute)| PackageId::from_source(source, attribute)),
            )
            .collect()
    }

    pub(crate) fn added(&self) -> Vec<PackageId> {
        self.marked(Mark::Adding)
    }

    fn marked(&self, mark: Mark) -> Vec<PackageId> {
        self.listed()
            .into_iter()
            .filter(|package| self.mark(package) == mark)
            .collect()
    }

    pub(crate) fn panel(&self, work: &Work, builds: &Builds) -> Option<Element> {
        let busy = work.is_busy();
        if self.is_unchanged() {
            return None;
        }
        let fresh: BTreeSet<String> = self.included.difference(&self.installed).cloned().collect();
        let (adding, removing) = (self.added(), self.marked(Mark::Removing));
        let named = |packages: &'_ [PackageId], apps: Vec<&str>| -> Vec<String> {
            packages
                .iter()
                .map(|package| package.attribute.clone())
                .chain(apps.into_iter().map(str::to_owned))
                .collect()
        };
        let added = named(&adding, self.apps.added());
        let removed = named(&removing, self.apps.removed());
        let rows = self.integration.rows(&self.included, &fresh);
        let system = self.sources.system_changes();
        let asks_unfree = self.allows_unfree()
            && !rows
                .iter()
                .any(|row| row.requirement == Requirement::Unfree);

        let body = column! {
            row! {
                icon(MaterialSymbol::CHANGE_CIRCLE)
                    .extent(Length::px(18.0))
                    .color(palette().accent);
                text(tr!("packages.plan.title")).label().semibold();
                spacer().grow(1.0);
                button(text(tr!("packages.action.discard")))
                    .ghost()
                    .enabled(!busy)
                    .on_press(|manager: &mut Manager| manager.discard());
                match work.running(Job::Apply) {
                    Some(stage) => motion::swap(
                        "working",
                        button(pane::working(stage)).primary().enabled(false),
                    ),
                    None => motion::swap(
                        "idle",
                        button(text(tr!("packages.action.apply")))
                            .primary()
                            .enabled(!busy && builds.allow_apply())
                            .on_press(|manager: &mut Manager| manager.apply()),
                    ),
                };
            }
            .gap(Space::SNUG)
            .align_items(Align::Center)
            .fill_width();
            if !added.is_empty() {
                motion::unfold(
                    "adding",
                    changed(tr!("packages.plan.adding"), palette().accent, &added),
                );
            }
            if !removed.is_empty() {
                motion::unfold(
                    "removing",
                    changed(tr!("packages.plan.removing"), palette().danger, &removed),
                );
            }
            for (build, reason) in builds.problems() {
                motion::unfold(("problem", build), problem(build, reason, busy));
            }
            if builds.is_checking() {
                motion::unfold("checking", pane::busy(tr!("packages.plan.checking")));
            }
            if !system.is_empty() {
                motion::unfold(
                    "system",
                    text(tr!("packages.plan.system"))
                        .caption()
                        .color(palette().warning)
                        .fill_width(),
                );
                for change in &system {
                    motion::unfold(
                        (&change.source, wording(&change.what).to_string(), change.added),
                        system_change(change),
                    );
                }
            }
            if asks_unfree {
                motion::unfold(
                    "unfree",
                    text(tr!("packages.needs.unfree")).caption().muted().fill_width(),
                );
            }
            if !rows.is_empty() {
                motion::unfold(
                    "settings",
                    text(tr!("packages.plan.settings"))
                        .caption()
                        .muted()
                        .fill_width(),
                );
                for row in &rows {
                    motion::unfold(row.requirement.key(), setting(row, busy));
                }
            }
        }
        .gap(Space::SNUG)
        .fill_width();

        Some(motion::unfold("plan", pane::panel(body)))
    }
}

fn problem(build: &Build, reason: &str, busy: bool) -> impl View {
    let dropped = build.clone();
    row! {
        icon(MaterialSymbol::ERROR)
            .extent(Length::px(16.0))
            .color(palette().danger);
        text(tr!(
            "packages.plan.problem",
            name = build.what.attribute(),
            reason = reason
        ))
        .caption()
        .grow(1.0);
        button(text(tr!("packages.action.revert")))
            .ghost()
            .small()
            .enabled(!busy)
            .on_press(move |manager: &mut Manager| manager.drop_build(&dropped));
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
    .fill_width()
}

fn wording(what: &Affected) -> Label {
    match what {
        Affected::Feature { module, option } => {
            tr!(
                "packages.plan.feature",
                name = option.as_deref().unwrap_or(module)
            )
        }
        Affected::Kernel(kernel) => tr!("packages.plan.kernel", name = kernel),
        Affected::Cache { address, .. } => tr!("packages.plan.cache", name = address),
        Affected::Held => tr!("packages.plan.held"),
    }
}

fn system_change(change: &SystemChange) -> impl View {
    let (symbol, tint) = match change.added {
        true => (MaterialSymbol::ADD_CIRCLE, palette().accent),
        false => (MaterialSymbol::DO_NOT_DISTURB_ON, palette().danger),
    };
    row! {
        icon(symbol).extent(Length::px(16.0)).color(tint);
        text(wording(&change.what)).caption().grow(1.0);
        text(change.source.clone()).caption().muted().no_wrap();
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
    .fill_width()
}

fn setting(row: &Row, busy: bool) -> impl View {
    let (title, detail) = match &row.requirement {
        Requirement::Option {
            path, description, ..
        } => (
            Label::from(path.clone()),
            Some(Label::from(summary(description))),
        ),
        Requirement::Group(name) => (tr!("packages.needs.group", name = name), None),
        Requirement::Unfree => (tr!("packages.needs.unfree"), None),
    };

    let package = row.package.clone();
    let key = row.requirement.key();
    row! {
        checkbox(row.on)
            .control_size(ControlSize::Small)
            .enabled(!busy)
            .on_toggle(move |plan: &mut Plan, on: bool| {
                plan.integration_mut().choose(&package, &key, on);
            });
        column! {
            text(title)
                .caption()
                .family(Family::parse(font::JETBRAINS_MONO))
                .color(palette().text);
            if let Some(detail) = detail {
                text(detail).caption().muted();
            }
        }
        .gap(Space::HAIR)
        .grow(1.0);
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
    .fill_width()
}

fn summary(description: &str) -> String {
    let detail: String = description
        .split_whitespace()
        .collect::<Vec<&str>>()
        .join(" ");
    let sentence = match detail.find(". ") {
        Some(end) => &detail[..=end],
        None => detail.as_str(),
    };
    match sentence.char_indices().nth(SUMMARY_LENGTH) {
        Some((end, _)) => format!("{}…", sentence[..end].trim_end()),
        None => sentence.to_owned(),
    }
}

fn changed(title: Label, tint: Color, names: &[String]) -> impl View {
    let listed = names
        .iter()
        .take(MAX_LISTED_NAMES)
        .map(String::as_str)
        .collect::<Vec<&str>>()
        .join("  ");
    let rest = names.len().saturating_sub(MAX_LISTED_NAMES);
    let detail = match rest {
        0 => listed,
        rest => tr!(
            "packages.plan.and-more",
            listed = &listed,
            count = &rest.to_string()
        )
        .to_string(),
    };
    row! {
        text(title).caption().color(tint).width(96.0).no_wrap();
        motion::swap(detail.clone(), text(detail).caption().color(palette().text)).grow(1.0);
    }
    .gap(Space::SNUG)
    .fill_width()
}
