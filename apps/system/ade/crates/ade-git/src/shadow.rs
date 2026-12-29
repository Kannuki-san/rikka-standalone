use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::claim::Claim;
use crate::difference::{self, Blob, Difference, path_of};
use crate::error::{Error, Result};
use crate::git::{Git, git};
use crate::movements::Movements;
use crate::repo::Repo;

const LARGEST_FILE: u64 = 4 * 1024 * 1024;
const MOST_FILES: usize = 50_000;
const MOST_BYTES: u64 = 512 * 1024 * 1024;
const MOST_GROWTH: u64 = 256 * 1024 * 1024;
const SCAN_LIMIT: Duration = Duration::from_secs(5);

const CONFIG: &str = "
[core]
	bare = false
	autocrlf = false
	safecrlf = false
	fsmonitor = false
	splitIndex = false
	logAllRefUpdates = false
[gc]
	auto = 0
";
const VERBATIM: &str = "* -text -eol -crlf -filter -ident -working-tree-encoding\n";
const CONVERTED: [&str; 3] = ["filter", "ident", "working-tree-encoding"];
const LINE_ENDINGS: [&str; 3] = ["text", "eol", "crlf"];
const UNSET: [&[u8]; 2] = [b"unspecified", b"unset"];
const SHARED_INDEX: &str = "sharedindex.";

/// What a working folder holds, remembered from one [`observe`](Shadow::observe) to the next in
/// a repository of its own, so that the person's index, history and hooks are never touched.
///
/// Ignored files, files above 4 MiB and nested repositories are left out.
#[derive(Debug)]
pub struct Shadow {
    root: PathBuf,
    git_dir: PathBuf,
    origin: Option<Repo>,
    movements: Option<Movements>,
    tree: Option<String>,
    grown: u64,
    claim: Claim,
}

impl Shadow {
    /// Remembers `root` as it is now, in a folder of `store` no other process uses. `origin` is
    /// the repository `root` is the top of, if it is one.
    pub fn open(root: &Path, origin: Option<&Repo>, store: &Path) -> Result<Shadow> {
        let claim = Claim::take(store, root)?;
        let mut shadow = Shadow {
            root: root.to_owned(),
            git_dir: claim.folder().join("git"),
            movements: origin.map(|repo| Movements::follow(repo.git_dir())),
            origin: origin.cloned(),
            tree: None,
            grown: 0,
            claim,
        };
        if shadow.claim.is_of(shadow.origin_dir())
            && weight(&shadow.git_dir.join("objects")) <= MOST_BYTES + MOST_GROWTH
        {
            match shadow.observe() {
                Ok(_) => return Ok(shadow),
                Err(error) => tracing::debug!(%error, "starting a snapshot store over"),
            }
        }
        shadow.seed()?;
        shadow.observe()?;
        shadow.grown = 0;
        shadow
            .claim
            .belongs_to(shadow.origin_dir())
            .map_err(|error| shadow.unwritable(&error))?;
        Ok(shadow)
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    #[must_use]
    pub fn is_from(&self, origin: Option<&Repo>) -> bool {
        self.origin_dir() == origin.map(Repo::git_dir)
    }

    /// Whether the store has gathered enough since it was opened to be worth starting over.
    #[must_use]
    pub fn is_overgrown(&self) -> bool {
        self.grown > MOST_GROWTH
    }

    /// Forgets everything kept, and remembers the folder as it is now.
    pub fn start_over(&mut self) -> Result<()> {
        self.seed()?;
        self.observe()?;
        self.grown = 0;
        Ok(())
    }

    /// What changed since the last time, but for what a merge, pull, checkout or the like brought
    /// from commits.
    pub fn observe(&mut self) -> Result<Vec<Difference>> {
        let stirred = self.scan()?;
        let steps = self
            .movements
            .as_mut()
            .map(Movements::steps)
            .unwrap_or_default();
        if stirred.is_empty() && self.tree.is_some() {
            return Ok(Vec::new());
        }

        self.take_in(&stirred)?;
        self.grown += stirred.bytes;
        let tree = self.git().arg("write-tree").read()?.trim().to_owned();
        let before = self.tree.replace(tree.clone());
        let Some(before) = before.filter(|before| *before != tree) else {
            return Ok(Vec::new());
        };
        let mut differences = self.between(&before, &tree, "--find-renames")?;
        for step in steps {
            match self.between(&step.from, &step.to, "--no-renames") {
                Ok(brought) => difference::drop_brought(&mut differences, brought),
                Err(error) => tracing::debug!(%error, "failed to read what git moved"),
            }
        }
        Ok(differences)
    }

    pub fn contents<'a>(
        &self,
        blobs: impl IntoIterator<Item = &'a Blob>,
    ) -> Result<HashMap<String, Vec<u8>>> {
        let asked: BTreeSet<&str> = blobs.into_iter().map(Blob::oid).collect();
        if asked.is_empty() {
            return Ok(HashMap::new());
        }
        let mut input = String::new();
        for oid in &asked {
            input.push_str(oid);
            input.push('\n');
        }
        let output = self
            .git()
            .args(["cat-file", "--batch"])
            .input(input.into_bytes())
            .read_bytes()?;
        difference::batch(&output)
            .filter(|read| read.len() == asked.len())
            .ok_or_else(|| Error::Refused("a snapshot lost its contents".to_owned()))
    }

    fn between(&self, from: &str, to: &str, renames: &str) -> Result<Vec<Difference>> {
        let output = self
            .git()
            .args(["diff-tree", "-r", "--raw", "-z", "--no-abbrev", renames])
            .args([from, to])
            .read_bytes()?;
        Ok(difference::parse(&output))
    }

    fn scan(&self) -> Result<Stirred> {
        self.refresh_excludes()
            .map_err(|error| self.unwritable(&error))?;
        let output = self
            .git()
            .args(["ls-files", "-z", "--modified", "--deleted", "--others"])
            .arg("--exclude-standard")
            .limit(SCAN_LIMIT)
            .read_bytes()?;

        let mut stirred = Stirred::default();
        for path in listed(&output) {
            if path.as_os_str().as_bytes().ends_with(b"/") {
                continue;
            }
            let at = self.root.join(&path);
            match at.symlink_metadata() {
                Err(_) => stirred.gone.push(path),
                Ok(found) if found.is_symlink() => stirred.present.push(path),
                Ok(found) if found.is_file() => {
                    if found.len() > LARGEST_FILE || File::open(&at).is_err() {
                        continue;
                    }
                    stirred.bytes += found.len();
                    stirred.present.push(path);
                }
                Ok(_) => stirred.gone.push(path),
            }
        }
        match stirred.present.len() > MOST_FILES || stirred.bytes > MOST_BYTES {
            true => Err(Error::TooLarge(self.root.clone())),
            false => Ok(stirred),
        }
    }

    fn take_in(&self, stirred: &Stirred) -> Result<()> {
        if !stirred.gone.is_empty() {
            self.git()
                .args(["update-index", "--force-remove", "-z", "--stdin"])
                .input(ended(&stirred.gone))
                .run()?;
        }
        if !stirred.present.is_empty() {
            self.git()
                .args(["update-index", "--add", "--remove", "--replace"])
                .args(["-z", "--stdin"])
                .input(ended(&stirred.present))
                .run()?;
        }
        Ok(())
    }

    fn seed(&mut self) -> Result<()> {
        self.tree = None;
        match std::fs::remove_dir_all(&self.git_dir) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(self.unwritable(&error));
            }
            _ => {}
        }

        let format = match &self.origin {
            Some(repo) => git(repo.root())
                .args(["rev-parse", "--show-object-format"])
                .read()?,
            None => "sha1".to_owned(),
        };
        git(self.claim.folder())
            .args(["init", "--quiet", "--bare", "--template="])
            .arg(format!("--object-format={}", format.trim()))
            .arg(&self.git_dir)
            .run()?;
        self.furnish().map_err(|error| self.unwritable(&error))?;
        if self.origin.is_some() {
            self.forget_misleading()?;
        }
        std::fs::write(self.git_dir.join("info/attributes"), VERBATIM)
            .map_err(|error| self.unwritable(&error))
    }

    fn furnish(&self) -> std::io::Result<()> {
        let config = self.git_dir.join("config");
        let mut settings = std::fs::read_to_string(&config)?;
        settings.push_str(CONFIG);
        std::fs::write(config, settings)?;
        std::fs::create_dir_all(self.git_dir.join("info"))?;

        let Some(repo) = &self.origin else {
            return Ok(());
        };
        let info = self.git_dir.join("objects/info");
        std::fs::create_dir_all(&info)?;
        let mut objects = repo.common_dir().join("objects").into_os_string();
        objects.push("\n");
        std::fs::write(info.join("alternates"), objects.as_bytes())?;
        copied_with_time(
            &repo.common_dir().join("info/attributes"),
            &self.git_dir.join("info/attributes"),
        )?;
        copied_with_time(&repo.git_dir().join("index"), &self.git_dir.join("index"))?;
        for entry in std::fs::read_dir(repo.git_dir())? {
            let name = entry?.file_name();
            if name.as_bytes().starts_with(SHARED_INDEX.as_bytes()) {
                copied_with_time(&repo.git_dir().join(&name), &self.git_dir.join(&name))?;
            }
        }
        Ok(())
    }

    fn forget_misleading(&self) -> Result<()> {
        let names = self.git().args(["ls-files", "-z"]).read_bytes()?;
        if names.is_empty() {
            return Ok(());
        }
        let attributes = self
            .git()
            .args(["check-attr", "-z", "--stdin"])
            .args(CONVERTED)
            .args(LINE_ENDINGS)
            .input(names)
            .read_bytes()?;
        let mut converted = BTreeSet::new();
        let mut ends_lines = self.ends_lines_everywhere();
        for (path, attribute) in assigned(&attributes) {
            match CONVERTED.iter().any(|known| known.as_bytes() == attribute) {
                true => {
                    converted.insert(path);
                }
                false => ends_lines = true,
            }
        }
        if ends_lines {
            let endings = self.git().args(["ls-files", "--eol", "-z"]).read_bytes()?;
            converted.extend(differing_endings(&endings));
        }

        let converted: Vec<PathBuf> = converted.into_iter().collect();
        self.take_in(&Stirred {
            gone: converted,
            ..Stirred::default()
        })
    }

    fn ends_lines_everywhere(&self) -> bool {
        git(&self.root)
            .args(["config", "--get", "core.autocrlf"])
            .read()
            .is_ok_and(|value| !matches!(value.trim(), "" | "false"))
    }

    fn refresh_excludes(&self) -> std::io::Result<()> {
        let Some(repo) = &self.origin else {
            return Ok(());
        };
        let theirs = read_if_exists(&repo.common_dir().join("info/exclude"))?;
        let at = self.git_dir.join("info/exclude");
        match read_if_exists(&at)? == theirs {
            true => Ok(()),
            false => std::fs::write(at, theirs),
        }
    }

    fn origin_dir(&self) -> Option<&Path> {
        self.origin.as_ref().map(Repo::git_dir)
    }

    fn git(&self) -> Git {
        git(&self.root)
            .env("GIT_DIR", &self.git_dir)
            .env("GIT_WORK_TREE", &self.root)
    }

    fn unwritable(&self, error: &std::io::Error) -> Error {
        Error::Create {
            path: self.git_dir.clone(),
            reason: error.to_string(),
        }
    }
}

#[derive(Debug, Default)]
struct Stirred {
    present: Vec<PathBuf>,
    gone: Vec<PathBuf>,
    bytes: u64,
}

impl Stirred {
    fn is_empty(&self) -> bool {
        self.present.is_empty() && self.gone.is_empty()
    }
}

fn listed(output: &[u8]) -> BTreeSet<PathBuf> {
    output
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .map(path_of)
        .collect()
}

fn ended(paths: &[PathBuf]) -> Vec<u8> {
    let mut input = Vec::new();
    for path in paths {
        input.extend_from_slice(path.as_os_str().as_bytes());
        input.push(0);
    }
    input
}

fn assigned(output: &[u8]) -> impl Iterator<Item = (PathBuf, &[u8])> {
    let mut fields = output.split(|byte| *byte == 0);
    std::iter::from_fn(move || Some((fields.next()?, fields.next()?, fields.next()?)))
        .filter(|(_, _, value)| !UNSET.contains(value))
        .map(|(path, attribute, _)| (path_of(path), attribute))
}

fn differing_endings(output: &[u8]) -> impl Iterator<Item = PathBuf> {
    output.split(|byte| *byte == 0).filter_map(|row| {
        let tab = row.iter().position(|byte| *byte == b'\t')?;
        let mut endings = row[..tab]
            .split(|byte| *byte == b' ')
            .filter(|word| !word.is_empty());
        let index = endings.next()?.strip_prefix(b"i/")?;
        let working = endings.next()?.strip_prefix(b"w/")?;
        (index != working).then(|| path_of(&row[tab + 1..]))
    })
}

fn read_if_exists(at: &Path) -> std::io::Result<Vec<u8>> {
    match std::fs::read(at) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        read => read,
    }
}

fn copied_with_time(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut source = match File::open(from) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        opened => opened?,
    };
    let modified = source.metadata()?.modified()?;
    let mut copy = File::create(to)?;
    std::io::copy(&mut source, &mut copy)?;
    copy.set_modified(modified)
}

fn weight(folder: &Path) -> u64 {
    let Ok(listing) = std::fs::read_dir(folder) else {
        return 0;
    };
    listing
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => weight(&entry.path()),
            Ok(_) => entry.metadata().map_or(0, |found| found.len()),
            Err(_) => 0,
        })
        .sum()
}
