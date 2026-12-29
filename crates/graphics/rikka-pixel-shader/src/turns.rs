use std::collections::HashMap;

use crate::error::{Error, Result};
use crate::words::{Kind, Word};

const MOST_TURNS: u64 = 20_000;

/// Words before parentheses and braces that begin no function.
const STATEMENTS: [&str; 5] = ["if", "for", "switch", "return", "else"];

/// The functions of one name, and how often what they hold runs.
#[derive(Debug)]
struct Function<'a> {
    name: &'a str,
    line: usize,
    /// How often the innermost loop of its own runs.
    turns: u64,
    calls: Vec<Call>,
    bodies: u32,
    /// How often they call their own name, which is another of them or the compiler refuses it.
    own_calls: u64,
}

#[derive(Clone, Copy, Debug)]
struct Call {
    function: usize,
    times: u64,
    line: usize,
}

/// Refuses loops that may not end, and loops and calls inside each other that run too often.
pub(crate) fn turns(words: &[Word<'_>]) -> Result<()> {
    let bodies = bodies(words);
    let mut functions: Vec<Function<'_>> = Vec::new();
    let mut known: HashMap<&str, usize> = HashMap::new();
    for body in &bodies {
        let function = *known.entry(body.name).or_insert_with(|| {
            functions.push(Function {
                name: body.name,
                line: words[body.name_at].line,
                turns: 1,
                calls: Vec::new(),
                bodies: 0,
                own_calls: 0,
            });
            functions.len() - 1
        });
        functions[function].bodies += 1;
    }
    walk(words, &bodies, &known, &mut functions)?;
    sum(functions)
}

struct Body<'a> {
    name: &'a str,
    name_at: usize,
    begins: usize,
    ends: usize,
}

/// Finds `name(…) {…}`, with type parameters and a semantic where there are some.
fn bodies<'a>(words: &[Word<'a>]) -> Vec<Body<'a>> {
    let text = |at: usize| words.get(at).map_or("", |word| word.text);
    let mut found = Vec::new();
    for (name_at, word) in words.iter().enumerate() {
        if word.kind != Kind::Name || STATEMENTS.contains(&word.text) {
            continue;
        }
        let given = match text(name_at + 1) {
            "<" => closing(words, name_at + 1, "<", ">").map_or(0, |end| end + 1),
            _ => name_at + 1,
        };
        if text(given) != "(" {
            continue;
        }
        let Some(mut begins) = closing(words, given, "(", ")").map(|end| end + 1) else {
            continue;
        };
        if text(begins) == ":" {
            begins += 2;
        }
        if text(begins) == "{" {
            found.push(Body {
                name: word.text,
                name_at,
                begins,
                ends: closing(words, begins, "{", "}").unwrap_or(words.len()),
            });
        }
    }
    found
}

fn closing(words: &[Word<'_>], from: usize, open: &str, close: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, word) in words.iter().enumerate().skip(from) {
        if word.text == open {
            depth += 1;
        } else if word.text == close {
            depth -= 1;
            if depth == 0 {
                return Some(at);
            }
        }
    }
    None
}

enum Scope {
    Braces(u64),
    Statement(u64),
}

/// Follows the braces to see how often loops and calls run. A loop without braces counts until
/// the next `;`.
fn walk(
    words: &[Word<'_>],
    bodies: &[Body<'_>],
    known: &HashMap<&str, usize>,
    functions: &mut [Function<'_>],
) -> Result<()> {
    let mut scopes: Vec<Scope> = Vec::new();
    let mut awaiting: Option<u64> = None;
    let mut bodies = bodies.iter().peekable();
    let mut within: Option<(usize, usize)> = None;
    let mut at = 0;
    while let Some(word) = words.get(at) {
        if let Some(body) = bodies.next_if(|body| body.begins <= at) {
            within = known.get(body.name).map(|function| (*function, body.ends));
        }
        within = within.filter(|(_, ends)| at < *ends);
        let around = scopes
            .iter()
            .map(|scope| match scope {
                Scope::Braces(turns) | Scope::Statement(turns) => *turns,
            })
            .fold(awaiting.unwrap_or(1), u64::saturating_mul);
        if word.kind == Kind::Name && word.text == "for" {
            let (turns, after) = turns_of(words, at)?;
            let Some((function, _)) = within else {
                return Err(Error::Unbounded { line: word.line });
            };
            let all = around.saturating_mul(turns);
            bounded(all, word.line)?;
            functions[function].turns = functions[function].turns.max(all);
            awaiting = Some(awaiting.unwrap_or(1).saturating_mul(turns));
            at = after;
            continue;
        }
        let is_call = words
            .get(at + 1)
            .is_some_and(|next| ["(", "<"].contains(&next.text));
        if let (Some((caller, _)), Some(function), true) = (within, known.get(word.text), is_call) {
            let called = Call {
                function: *function,
                times: around,
                line: word.line,
            };
            let caller = &mut functions[caller];
            match caller.name == word.text {
                true if caller.bodies == 1 => {
                    return Err(Error::Recursive {
                        name: word.text.to_owned(),
                        line: word.line,
                    });
                }
                true => caller.own_calls = caller.own_calls.saturating_add(around),
                false => caller.calls.push(called),
            }
        }
        match word.text {
            "{" => scopes.push(Scope::Braces(awaiting.take().unwrap_or(1))),
            "}" => {
                scopes.pop();
                while let Some(Scope::Statement(_)) = scopes.last() {
                    scopes.pop();
                }
            }
            ";" => {
                while let Some(Scope::Statement(_)) = scopes.last() {
                    scopes.pop();
                }
                awaiting = None;
            }
            _ => {
                if let Some(turns) = awaiting.take() {
                    scopes.push(Scope::Statement(turns));
                }
            }
        }
        at += 1;
    }
    Ok(())
}

/// Adds up what calls run, from the functions that call no other to those that call them.
fn sum(mut functions: Vec<Function<'_>>) -> Result<()> {
    let mut callers: Vec<Vec<(usize, Call)>> = functions.iter().map(|_| Vec::new()).collect();
    let mut waiting: Vec<usize> = Vec::with_capacity(functions.len());
    for (caller, function) in functions.iter().enumerate() {
        waiting.push(function.calls.len());
        for call in &function.calls {
            callers[call.function].push((caller, *call));
        }
    }
    let mut called = vec![0u64; functions.len()];
    let mut ready: Vec<usize> = (0..functions.len())
        .filter(|function| waiting[*function] == 0)
        .collect();
    while let Some(function) = ready.pop() {
        let Function {
            turns,
            bodies,
            own_calls,
            line,
            ..
        } = &mut functions[function];
        let deepest = (*own_calls).max(1).saturating_pow(*bodies - 1);
        *turns = called[function].max(*turns).saturating_mul(deepest);
        bounded(*turns, *line)?;
        for (caller, call) in std::mem::take(&mut callers[function]) {
            let turns = call.times.saturating_mul(functions[function].turns);
            called[caller] = called[caller].saturating_add(turns);
            bounded(called[caller], call.line)?;
            waiting[caller] -= 1;
            if waiting[caller] == 0 {
                ready.push(caller);
            }
        }
    }
    let endless = functions.iter().zip(&waiting).find(|(_, left)| **left > 0);
    match endless {
        Some((function, _)) => Err(Error::Recursive {
            name: function.name.to_owned(),
            line: function.line,
        }),
        None => Ok(()),
    }
}

fn bounded(turns: u64, line: usize) -> Result<()> {
    match turns > MOST_TURNS {
        true => Err(Error::Endless {
            line,
            turns,
            most: MOST_TURNS,
        }),
        false => Ok(()),
    }
}

/// Reads `for (int i = 0; i < 8; i++)` and tells its count and where its body begins.
fn turns_of(words: &[Word<'_>], at: usize) -> Result<(u64, usize)> {
    let line = words[at].line;
    let unbounded = Error::Unbounded { line };
    let shape = |offset: usize| words.get(at + offset).map(|word| (word.kind, word.text));
    let number = |offset: usize| {
        let (kind, text) = shape(offset)?;
        (kind == Kind::Number)
            .then(|| text.trim_end_matches(['u', 'U']).parse::<u64>().ok())
            .flatten()
    };
    let name = match (shape(1), shape(2), shape(3), shape(4)) {
        (Some((_, "(")), Some((_, "int" | "uint")), Some((Kind::Name, name)), Some((_, "="))) => {
            name
        }
        _ => return Err(unbounded),
    };
    let negative = matches!(shape(5), Some((_, "-")));
    let mut next = 5 + usize::from(negative);
    let start = number(next).ok_or(Error::Unbounded { line })?;
    let is = |offset: usize, text: &str| shape(offset).is_some_and(|(_, word)| word == text);
    if !(is(next + 1, ";") && is(next + 2, name) && is(next + 3, "<")) {
        return Err(unbounded);
    }
    next += 4;
    let inclusive = is(next, "=");
    next += usize::from(inclusive);
    let end = number(next).ok_or(Error::Unbounded { line })?;
    let counts_up = is(next + 1, ";")
        && ((is(next + 2, name) && is(next + 3, "+") && is(next + 4, "+"))
            || (is(next + 2, "+") && is(next + 3, "+") && is(next + 4, name)))
        && is(next + 5, ")");
    if !counts_up || assigned(&words[at + next + 6..], name) {
        return Err(unbounded);
    }
    let last = end.saturating_add(u64::from(inclusive));
    let turns = match negative {
        true => last.saturating_add(start),
        false => last.saturating_sub(start),
    };
    Ok((turns.max(1), at + next + 6))
}

/// Whether the loop's body writes to its counter, which could keep it from ending.
fn assigned(body: &[Word<'_>], name: &str) -> bool {
    let mut depth = 0usize;
    for (at, word) in body.iter().enumerate() {
        match word.text {
            "{" => depth += 1,
            "}" if depth <= 1 => return false,
            "}" => depth -= 1,
            ";" if depth == 0 => return false,
            text if text == name && word.kind == Kind::Name => {
                let sign = |offset: usize| body.get(at + offset).map_or("", |word| word.text);
                let before = |offset: usize| {
                    at.checked_sub(offset)
                        .and_then(|at| body.get(at))
                        .map_or("", |word| word.text)
                };
                let written = sign(1) == "=" && sign(2) != "=";
                let combined =
                    ["+", "-", "*", "/", "%", "&", "|", "^"].contains(&sign(1)) && sign(2) == "=";
                let stepped = (sign(1) == "+" && sign(2) == "+")
                    || (sign(1) == "-" && sign(2) == "-")
                    || (before(1) == "-" && before(2) == "-");
                let lent = ["inout", "out"].contains(&before(2));
                if written || combined || stepped || lent {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}
