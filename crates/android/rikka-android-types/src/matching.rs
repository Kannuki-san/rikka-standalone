use crate::{Host, Intent, IntentFilter, PatternMatcher};

const ACTION_MAIN: &str = "android.intent.action.MAIN";
const DEFAULT: &str = "android.intent.category.DEFAULT";

const MATCH_EMPTY: i32 = 0x0100_0000;
const MATCH_SCHEME: i32 = 0x0200_0000;
const MATCH_HOST: i32 = 0x0300_0000;
const MATCH_PORT: i32 = 0x0400_0000;
const MATCH_PATH: i32 = 0x0500_0000;
const MATCH_TYPE: i32 = 0x0600_0000;
const ADJUSTMENT_NORMAL: i32 = 0x0000_8000;

const LITERAL: i32 = 0;
const PREFIX: i32 = 1;
const GLOB: i32 = 2;
const SUFFIX: i32 = 4;

impl IntentFilter {
    /// How well an intent fits, or none if it does not. With `needs_default` the
    /// filter has to be open to intents that name nobody.
    #[must_use]
    pub fn quality(
        &self,
        intent: &Intent,
        mime_type: Option<&str>,
        needs_default: bool,
    ) -> Option<i32> {
        quality(self, intent, mime_type, needs_default)
    }
}

fn quality(
    filter: &IntentFilter,
    intent: &Intent,
    mime_type: Option<&str>,
    needs_default: bool,
) -> Option<i32> {
    let has =
        |texts: &[Option<String>], wanted: &str| texts.iter().flatten().any(|text| text == wanted);
    if let Some(action) = &intent.action {
        if !has(&filter.actions, action) {
            return None;
        }
    } else if filter.actions.is_empty() {
        return None;
    }
    let categories = filter.categories.as_deref().unwrap_or_default();
    let wanted = intent.categories.iter().flatten();
    if !wanted.into_iter().all(|category| has(categories, category)) {
        return None;
    }
    if needs_default && !has(categories, DEFAULT) && !is_main(filter) {
        return None;
    }
    data_quality(filter, intent, mime_type)
}

fn is_main(filter: &IntentFilter) -> bool {
    filter
        .actions
        .iter()
        .flatten()
        .any(|action| action == ACTION_MAIN)
}

fn data_quality(filter: &IntentFilter, intent: &Intent, mime_type: Option<&str>) -> Option<i32> {
    let types = filter.types.as_deref();
    let schemes = filter.schemes.as_deref();
    let data = intent.data.as_ref();
    let scheme = data.and_then(|data| data.scheme());
    if types.is_none() && schemes.is_none() {
        let is_empty = mime_type.is_none() && data.is_none();
        return is_empty.then_some(MATCH_EMPTY + ADJUSTMENT_NORMAL);
    }
    let mut quality = MATCH_EMPTY;
    match schemes {
        Some(schemes) => {
            let scheme = scheme?;
            if !schemes.iter().flatten().any(|known| known == scheme) {
                return None;
            }
            quality = MATCH_SCHEME;
            let data = data?;
            if !filter.scheme_specific_parts.is_empty() {
                let part = data.scheme_specific_part()?;
                if !filter
                    .scheme_specific_parts
                    .iter()
                    .any(|known| matches(known, part))
                {
                    return None;
                }
            } else if !filter.hosts.is_empty() {
                let host = data.host()?;
                let of_host = filter.hosts.iter().filter(|known| known.matches(host));
                let port = port(&data.0);
                let best = of_host
                    .filter_map(|known| match known.port {
                        ..0 => Some(MATCH_HOST),
                        wanted => (Some(wanted) == port).then_some(MATCH_PORT),
                    })
                    .max()?;
                quality = best;
                if !filter.paths.is_empty() {
                    let path = data.path()?;
                    if !filter.paths.iter().any(|known| matches(known, path)) {
                        return None;
                    }
                    quality = MATCH_PATH;
                }
            }
        }
        None => {
            if !matches!(scheme, None | Some("" | "content" | "file")) {
                return None;
            }
        }
    }
    match (types, mime_type) {
        (Some(types), Some(mime_type)) => {
            let is_known = types
                .iter()
                .flatten()
                .any(|known| type_matches(known, mime_type));
            is_known.then_some(MATCH_TYPE + ADJUSTMENT_NORMAL)
        }
        (Some(_), None) | (None, Some(_)) => None,
        (None, None) => Some(quality + ADJUSTMENT_NORMAL),
    }
}

impl Host {
    /// Whether this is the host of an address, or stands for it.
    #[must_use]
    pub fn matches(&self, host: &str) -> bool {
        let wanted = self.host.as_deref().unwrap_or_default();
        match self.is_wild {
            true => host.to_lowercase().ends_with(&wanted.to_lowercase()),
            false => host.eq_ignore_ascii_case(wanted),
        }
    }
}

fn port(address: &str) -> Option<i32> {
    let authority = address.split_once("//")?.1.split(['/', '?', '#']).next()?;
    authority.rsplit_once(':')?.1.parse().ok()
}

fn type_matches(known: &str, wanted: &str) -> bool {
    let wanted = wanted.split(';').next().unwrap_or(wanted).trim();
    if known == wanted || known == "*" || known == "*/*" || wanted == "*/*" {
        return true;
    }
    let main = |kind: &str| kind.split('/').next().map(str::to_owned);
    let is_partial = |kind: &str| !kind.contains('/') || kind.ends_with("/*");
    (is_partial(known) || is_partial(wanted)) && main(known) == main(wanted)
}

fn matches(matcher: &PatternMatcher, text: &str) -> bool {
    let pattern = matcher.pattern.as_deref().unwrap_or_default();
    match matcher.kind {
        LITERAL => pattern == text,
        PREFIX => text.starts_with(pattern),
        SUFFIX => text.ends_with(pattern),
        GLOB => glob(pattern.as_bytes(), text.as_bytes()),
        _ => false,
    }
}

fn glob(pattern: &[u8], text: &[u8]) -> bool {
    let (unit, rest) = match pattern {
        [] => return text.is_empty(),
        [b'\\', letter, rest @ ..] => (Some(*letter), rest),
        [b'.', rest @ ..] => (None, rest),
        [letter, rest @ ..] => (Some(*letter), rest),
    };
    let fits = |letter: &u8| unit.is_none_or(|unit| unit == *letter);
    if let [b'*', rest @ ..] = rest {
        let run = text.iter().take_while(|letter| fits(letter)).count();
        return (0..=run).any(|taken| glob(rest, &text[taken..]));
    }
    match text {
        [first, after @ ..] if fits(first) => glob(rest, after),
        _ => false,
    }
}
