use std::str::FromStr;

const CARGO_SWITCH: &str = "--bench";

/// The arguments a benchmark was started with, without the `--bench` every benchmark gets.
///
/// Words name what to run, `--switch` turns something on and `--name=value` sets something.
#[derive(Clone, Debug)]
pub struct Arguments {
    all: Vec<String>,
}

impl Arguments {
    /// The arguments of this process.
    #[must_use]
    pub fn read() -> Self {
        Self {
            all: std::env::args()
                .skip(1)
                .filter(|argument| argument != CARGO_SWITCH)
                .collect(),
        }
    }

    /// The arguments that are no switch and set nothing.
    pub fn words(&self) -> impl Iterator<Item = &str> {
        self.all
            .iter()
            .map(String::as_str)
            .filter(|argument| !argument.starts_with("--"))
    }

    /// Whether to run `name`: every name runs when no word is given, else those containing one.
    #[must_use]
    pub fn picks(&self, name: &str) -> bool {
        self.words().next().is_none() || self.words().any(|word| name.contains(word))
    }

    /// Whether `--name` is given.
    #[must_use]
    pub fn has(&self, name: &str) -> bool {
        self.all
            .iter()
            .any(|argument| argument.strip_prefix("--") == Some(name))
    }

    /// The value of `--name=value`.
    ///
    /// # Panics
    ///
    /// When the value is not a `T`.
    #[must_use]
    pub fn value<T: FromStr>(&self, name: &str) -> Option<T> {
        let text = self
            .all
            .iter()
            .filter_map(|argument| argument.strip_prefix("--")?.split_once('='))
            .find_map(|(given, value)| (given == name).then_some(value))?;
        match text.parse() {
            Ok(value) => Some(value),
            Err(_) => panic!("--{name} cannot be {text}"),
        }
    }
}
