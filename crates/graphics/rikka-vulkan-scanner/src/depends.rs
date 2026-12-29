use crate::error::{Error, Result};

/// Whether `holds` makes a dependency true: `+` asks for both sides, `,` for
/// one of them, and both bind alike from left to right.
pub(crate) fn is_met(depends: &str, holds: &impl Fn(&str) -> bool) -> Result<bool> {
    let mut rest = depends;
    let met = expression(&mut rest, holds);
    match (met, rest) {
        (Some(met), "") => Ok(met),
        _ => Err(Error::Dependency(depends.to_owned())),
    }
}

fn expression(rest: &mut &str, holds: &impl Fn(&str) -> bool) -> Option<bool> {
    let mut met = operand(rest, holds)?;
    loop {
        let operator = match rest.as_bytes().first() {
            Some(operator @ (b'+' | b',')) => *operator,
            _ => return Some(met),
        };
        *rest = &rest[1..];
        let other = operand(rest, holds)?;
        met = match operator {
            b'+' => met && other,
            _ => met || other,
        };
    }
}

fn operand(rest: &mut &str, holds: &impl Fn(&str) -> bool) -> Option<bool> {
    if let Some(inner) = rest.strip_prefix('(') {
        *rest = inner;
        let met = expression(rest, holds)?;
        *rest = rest.strip_prefix(')')?;
        return Some(met);
    }
    let end = rest.find(['+', ',', '(', ')']).unwrap_or(rest.len());
    let (name, after) = rest.split_at(end);
    *rest = after;
    (!name.is_empty()).then(|| holds(name))
}
