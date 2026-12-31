use std::collections::BTreeMap;

use crate::document::{Expression, Role, Suppression, Viseme};
use crate::key::Key;

const ON: f32 = 0.5;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Suppressed {
    Blink,
    LookAt,
    Mouth,
}

fn suppressed_as(expression: &Expression) -> Option<Suppressed> {
    expression.roles.iter().find_map(|role| match role {
        Role::Vrm { preset } => match preset.as_str() {
            "blink" | "blinkLeft" | "blinkRight" => Some(Suppressed::Blink),
            "lookUp" | "lookDown" | "lookLeft" | "lookRight" => Some(Suppressed::LookAt),
            "aa" | "ih" | "ou" | "ee" | "oh" => Some(Suppressed::Mouth),
            _ => None,
        },
        Role::Viseme { sound } => (*sound != Viseme::Sil).then_some(Suppressed::Mouth),
        Role::Panel { .. } | Role::Unified { .. } => None,
    })
}

pub(crate) fn expand(expressions: &[Expression], asked: &BTreeMap<Key, f32>) -> BTreeMap<Key, f32> {
    let weights: Vec<f32> = expressions
        .iter()
        .map(|expression| {
            let weight = asked.get(&expression.key).copied().unwrap_or(0.0);
            match expression.binary {
                true => f32::from(weight > ON),
                false => weight,
            }
        })
        .collect();
    let remaining = |kind: Suppressed| {
        expressions
            .iter()
            .zip(&weights)
            .map(|(expression, &weight)| {
                let suppression = match kind {
                    Suppressed::Blink => expression.blink,
                    Suppressed::LookAt => expression.look_at,
                    Suppressed::Mouth => expression.mouth,
                };
                match suppression {
                    Suppression::None => 1.0,
                    Suppression::Block => 1.0 - f32::from(weight > 0.0),
                    Suppression::Blend => 1.0 - weight.clamp(0.0, 1.0),
                }
            })
            .fold(1.0, f32::min)
    };
    let (blink, look_at, mouth) = (
        remaining(Suppressed::Blink),
        remaining(Suppressed::LookAt),
        remaining(Suppressed::Mouth),
    );
    let asked = expressions.iter().zip(weights).map(|(expression, weight)| {
        let factor = match suppressed_as(expression) {
            Some(Suppressed::Blink) => blink,
            Some(Suppressed::LookAt) => look_at,
            Some(Suppressed::Mouth) => mouth,
            None => 1.0,
        };
        weight * factor
    });
    spread(expressions, asked.collect())
        .map(|(expression, strength)| (expression.key.clone(), strength))
        .collect()
}

pub(crate) fn included<'e>(
    expressions: &'e [Expression],
    whole: &Key,
) -> Vec<(&'e Expression, f32)> {
    let asked = expressions
        .iter()
        .map(|expression| f32::from(expression.key == *whole));
    let mut included: Vec<_> = spread(expressions, asked.collect()).collect();
    included.sort_by_key(|(expression, _)| expression.key != *whole);
    included
}

fn spread(
    expressions: &[Expression],
    mut strengths: Vec<f32>,
) -> impl Iterator<Item = (&Expression, f32)> {
    let places: BTreeMap<&Key, usize> = expressions
        .iter()
        .enumerate()
        .map(|(place, expression)| (&expression.key, place))
        .collect();
    let included = |place: usize| {
        let binds = expressions[place].expressions.iter();
        binds.filter_map(|bind| Some((*places.get(&bind.expression)?, bind.weight)))
    };
    let mut includers = vec![0usize; expressions.len()];
    for (target, _) in (0..expressions.len()).flat_map(included) {
        includers[target] += 1;
    }
    let mut settled: Vec<usize> = (0..expressions.len())
        .filter(|&place| includers[place] == 0)
        .collect();
    while let Some(place) = settled.pop() {
        for (target, weight) in included(place) {
            strengths[target] += strengths[place] * weight;
            includers[target] -= 1;
            if includers[target] == 0 {
                settled.push(target);
            }
        }
    }
    expressions
        .iter()
        .zip(strengths)
        .filter(|(_, strength)| *strength != 0.0)
}
