use std::collections::BTreeSet;

use rikka_nix::{Flake, FlakeRef, LockedRef, Source, Sources};

use crate::outline::Feature;

/// The repositories a system uses, with the changes that wait to be applied.
///
/// It also holds repositories the system takes nothing from yet. Those are
/// never written: neither they nor their binary caches reach the system.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StagedSources {
    saved: Sources,
    staged: Sources,
}

/// A waiting change that reaches beyond one package.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SystemChange {
    pub source: String,
    pub what: Affected,
    pub added: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Affected {
    /// A module, with the option it is switched on by.
    Feature {
        module: String,
        option: Option<String>,
    },
    Kernel(String),
    Cache {
        address: String,
        keys: BTreeSet<String>,
    },
    Held,
}

type Switches = BTreeSet<(String, Option<String>)>;

impl StagedSources {
    /// Every repository, those waiting to be removed included.
    #[must_use]
    pub fn names(&self) -> BTreeSet<&str> {
        self.staged
            .iter()
            .chain(self.saved.iter())
            .map(|(name, _)| name)
            .collect()
    }

    /// The repository as staged, or as saved when it is waiting to be removed.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Source> {
        self.staged.get(name).or_else(|| self.saved.get(name))
    }

    #[must_use]
    pub fn flake(&self, name: &str) -> Option<&Flake> {
        self.get(name)?.flake.as_ref()
    }

    /// The name a repository was added under.
    #[must_use]
    pub fn named_for(&self, reference: &FlakeRef) -> Option<&str> {
        self.names().into_iter().find(|name| {
            self.flake(name)
                .is_some_and(|flake| flake.reference.is_same_repository(reference))
        })
    }

    /// Every repository as it stands now: what the system uses as saved, the
    /// others as staged.
    pub fn settled(&self) -> impl Iterator<Item = (&str, &Source)> {
        self.names().into_iter().filter_map(|name| {
            let source = match self.is_used(name) {
                true => self.saved.get(name),
                false => self.staged.get(name),
            };
            Some((name, source?))
        })
    }

    #[must_use]
    pub fn is_leaving(&self, name: &str) -> bool {
        self.staged.get(name).is_none() && self.saved.get(name).is_some()
    }

    /// Whether the system as it runs takes something from the repository.
    #[must_use]
    pub fn is_used(&self, name: &str) -> bool {
        self.saved.get(name).is_some_and(is_written)
    }

    /// Adds a repository, or moves an unused one to another revision.
    pub fn know(&mut self, name: &str, source: Source) {
        self.staged.insert(name, source);
    }

    pub fn relock(&mut self, name: &str, locked: LockedRef) {
        if let Some(flake) = self.flake_mut(name) {
            flake.locked = locked;
        }
    }

    pub fn remove(&mut self, name: &str) {
        self.staged.remove(name);
    }

    pub fn restore(&mut self, name: &str) {
        if let Some(saved) = self.saved.get(name) {
            self.staged.insert(name, saved.clone());
            self.keep_one_kernel();
        }
    }

    pub fn include(&mut self, name: &str, attribute: &str) {
        self.restore_if_leaving(name);
        if let Some(flake) = self.flake_mut(name) {
            flake.packages.insert(attribute.to_owned());
        }
    }

    pub fn exclude(&mut self, name: &str, attribute: &str) {
        if let Some(flake) = self.flake_mut(name) {
            flake.packages.remove(attribute);
        }
    }

    #[must_use]
    pub fn is_installed(&self, name: &str, attribute: &str) -> bool {
        holds(&self.saved, name, attribute)
    }

    #[must_use]
    pub fn is_included(&self, name: &str, attribute: &str) -> bool {
        holds(&self.staged, name, attribute)
    }

    /// Every package that is installed or waits to be, by repository.
    pub fn packages(&self) -> impl Iterator<Item = (&str, &str)> {
        let mut packages: BTreeSet<(&str, &str)> = packages(&self.saved).collect();
        packages.extend(self::packages(&self.staged));
        packages.into_iter()
    }

    #[must_use]
    pub fn has_feature(&self, name: &str, feature: &Feature) -> bool {
        self.flake(name).is_some_and(|flake| {
            flake
                .features
                .get(&feature.module)
                .is_some_and(|options| match &feature.option {
                    Some(option) => options.contains(option),
                    None => true,
                })
        })
    }

    pub fn set_feature(&mut self, name: &str, feature: &Feature, on: bool) {
        self.restore_if_leaving(name);
        let Some(flake) = self.flake_mut(name) else {
            return;
        };
        if on {
            let options = flake.features.entry(feature.module.clone()).or_default();
            options.extend(feature.option.clone());
            return;
        }
        let Some(options) = flake.features.get_mut(&feature.module) else {
            return;
        };
        if let Some(option) = &feature.option {
            options.remove(option);
        }
        if options.is_empty() {
            flake.features.remove(&feature.module);
        }
    }

    /// Chooses the kernel the system boots; a system has only one.
    pub fn set_kernel(&mut self, name: &str, kernel: Option<String>) {
        self.restore_if_leaving(name);
        if kernel.is_some() {
            for (_, source) in self.staged.iter_mut() {
                if let Some(flake) = &mut source.flake {
                    flake.kernel = None;
                }
            }
        }
        if let Some(flake) = self.flake_mut(name) {
            flake.kernel = kernel;
        }
    }

    /// The kernel waiting to be chosen, with its repository.
    #[must_use]
    pub fn new_kernel(&self) -> Option<(&str, &str)> {
        self.staged.iter().find_map(|(name, _)| {
            let kernel = kernel(&self.staged, name)?;
            (self::kernel(&self.saved, name) != Some(kernel)).then_some((name, kernel))
        })
    }

    /// Goes back to the kernel the system boots now.
    pub fn revert_kernel(&mut self) {
        for (name, source) in self.staged.iter_mut() {
            if let Some(flake) = &mut source.flake {
                flake.kernel = kernel(&self.saved, name).map(str::to_owned);
            }
        }
    }

    pub fn set_held(&mut self, name: &str, held: bool) {
        if let Some(flake) = self.flake_mut(name) {
            flake.held = held;
        }
    }

    /// Trusts a binary cache for these keys alone, or no longer.
    pub fn trust_cache(&mut self, name: &str, address: &str, keys: Option<BTreeSet<String>>) {
        let Some(source) = self.staged.get_mut(name) else {
            return;
        };
        match keys {
            Some(keys) => {
                source.caches.insert(address.to_owned(), keys);
            }
            None => {
                source.caches.remove(address);
            }
        }
    }

    /// What the `sources` module will hold.
    #[must_use]
    pub fn written(&self) -> Sources {
        written(&self.staged)
    }

    #[must_use]
    pub fn is_changed(&self) -> bool {
        !used(&self.staged).eq(used(&self.saved))
    }

    pub fn discard(&mut self) {
        let idle: Vec<(String, Source)> = self
            .staged
            .iter()
            .filter(|(name, _)| self.saved.get(name).is_none())
            .filter_map(|(name, source)| Some((name.to_owned(), idled(source)?)))
            .collect();
        self.staged = self.saved.clone();
        for (name, source) in idle {
            self.staged.insert(name, source);
        }
    }

    /// Takes what the system now uses, and keeps the changes still waiting.
    pub fn rebase(&mut self, saved: Sources) {
        let mut rebased = Sources::default();
        let mut names: BTreeSet<String> = self.names().into_iter().map(str::to_owned).collect();
        names.extend(saved.iter().map(|(name, _)| name.to_owned()));
        for name in names {
            let source = rebased_source(
                self.saved.get(&name),
                self.staged.get(&name),
                saved.get(&name),
            );
            if let Some(source) = source {
                rebased.insert(name, source);
            }
        }
        self.staged = rebased;
        self.saved = saved;
        self.keep_one_kernel();
    }

    /// The waiting changes other than packages.
    #[must_use]
    pub fn system_changes(&self) -> Vec<SystemChange> {
        let (before, after) = (affected(&self.saved), affected(&self.staged));
        let changed = |added: bool, change: &(String, Affected)| SystemChange {
            source: change.0.clone(),
            what: change.1.clone(),
            added,
        };
        after
            .difference(&before)
            .map(|change| changed(true, change))
            .chain(
                before
                    .difference(&after)
                    .map(|change| changed(false, change)),
            )
            .collect()
    }

    fn keep_one_kernel(&mut self) {
        let holders: Vec<&str> = self
            .staged
            .iter()
            .map(|(name, _)| name)
            .filter(|name| kernel(&self.staged, name).is_some())
            .collect();
        if holders.len() < 2 {
            return;
        }
        let chosen = self.new_kernel().map_or(holders[0], |(name, _)| name);
        let chosen = chosen.to_owned();
        for (name, source) in self.staged.iter_mut() {
            if let Some(flake) = &mut source.flake
                && name != chosen
            {
                flake.kernel = None;
            }
        }
    }

    fn restore_if_leaving(&mut self, name: &str) {
        if self.is_leaving(name) {
            self.restore(name);
        }
    }

    fn flake_mut(&mut self, name: &str) -> Option<&mut Flake> {
        self.staged.get_mut(name)?.flake.as_mut()
    }
}

fn holds(sources: &Sources, name: &str, attribute: &str) -> bool {
    sources
        .get(name)
        .and_then(|source| source.flake.as_ref())
        .is_some_and(|flake| flake.packages.contains(attribute))
}

fn packages(sources: &Sources) -> impl Iterator<Item = (&str, &str)> {
    sources.iter().flat_map(|(name, source)| {
        source
            .flake
            .iter()
            .flat_map(|flake| &flake.packages)
            .map(move |package| (name, package.as_str()))
    })
}

fn kernel<'a>(sources: &'a Sources, name: &str) -> Option<&'a str> {
    sources.get(name)?.flake.as_ref()?.kernel.as_deref()
}

fn is_written(source: &Source) -> bool {
    match &source.flake {
        Some(flake) => !flake.is_idle(),
        None => !source.caches.is_empty(),
    }
}

fn used(sources: &Sources) -> impl Iterator<Item = (&str, &Source)> {
    sources.iter().filter(|(_, source)| is_written(source))
}

fn written(sources: &Sources) -> Sources {
    used(sources)
        .map(|(name, source)| (name.to_owned(), source.clone()))
        .collect()
}

fn idled(source: &Source) -> Option<Source> {
    let flake = source.flake.as_ref()?;
    Some(Source {
        flake: Some(flake.idled()),
        caches: source.caches.clone(),
    })
}

fn affected(sources: &Sources) -> BTreeSet<(String, Affected)> {
    let mut affected = BTreeSet::new();
    for (name, source) in used(sources) {
        let mut add = |what| affected.insert((name.to_owned(), what));
        for (address, keys) in &source.caches {
            add(Affected::Cache {
                address: address.clone(),
                keys: keys.clone(),
            });
        }
        let Some(flake) = &source.flake else {
            continue;
        };
        for (module, option) in switches(flake) {
            add(Affected::Feature { module, option });
        }
        if let Some(kernel) = &flake.kernel {
            add(Affected::Kernel(kernel.clone()));
        }
        if flake.held {
            add(Affected::Held);
        }
    }
    affected
}

fn switches(flake: &Flake) -> Switches {
    flake
        .features
        .iter()
        .flat_map(|(module, options)| {
            let switched: Vec<Option<String>> = match options.is_empty() {
                true => vec![None],
                false => options.iter().cloned().map(Some).collect(),
            };
            switched
                .into_iter()
                .map(move |option| (module.clone(), option))
        })
        .collect()
}

fn rebased_source(
    old: Option<&Source>,
    mine: Option<&Source>,
    new: Option<&Source>,
) -> Option<Source> {
    let nothing = Source::default();
    match (mine, new) {
        (None, None) => None,
        (None, Some(new)) => old.is_none().then(|| new.clone()),
        (Some(mine), None) => match old {
            None => Some(mine.clone()),
            Some(old) => gone_from_system(old, mine),
        },
        (Some(mine), Some(new)) if old.is_none() && !is_written(mine) => Some(new.clone()),
        (Some(mine), Some(new)) => {
            let old = old.unwrap_or(&nothing);
            Some(Source {
                flake: match (&mine.flake, &new.flake) {
                    (Some(mine), Some(new)) => Some(rebased_flake(old.flake.as_ref(), mine, new)),
                    (_, new) => new.clone(),
                },
                caches: chosen(&old.caches, &mine.caches, &new.caches),
            })
        }
    }
}

fn gone_from_system(old: &Source, mine: &Source) -> Option<Source> {
    let Some(flake) = &mine.flake else {
        return (mine != old).then(|| mine.clone());
    };
    Some(Source {
        flake: Some(rebased_flake(old.flake.as_ref(), flake, &flake.idled())),
        caches: mine.caches.clone(),
    })
}

fn rebased_flake(old: Option<&Flake>, mine: &Flake, new: &Flake) -> Flake {
    let idle = mine.idled();
    let old = old.unwrap_or(&idle);
    let mut rebased = new.clone();
    rebased.packages = moved(&old.packages, &mine.packages, &new.packages);
    rebased.features.clear();
    for (module, option) in moved(&switches(old), &switches(mine), &switches(new)) {
        rebased.features.entry(module).or_default().extend(option);
    }
    rebased.kernel = chosen(&old.kernel, &mine.kernel, &new.kernel);
    rebased.held = chosen(&old.held, &mine.held, &new.held);
    rebased
}

fn chosen<T: Clone + PartialEq>(old: &T, mine: &T, new: &T) -> T {
    match mine == old {
        true => new.clone(),
        false => mine.clone(),
    }
}

fn moved<T: Clone + Ord>(old: &BTreeSet<T>, mine: &BTreeSet<T>, new: &BTreeSet<T>) -> BTreeSet<T> {
    new.iter()
        .filter(|item| mine.contains(item) || !old.contains(item))
        .chain(mine.difference(old))
        .cloned()
        .collect()
}
