use std::sync::Arc;

use rikka_nt_kernel::subsystem::ObjectRef;

use super::animation::Moment;
use super::picture::Item;
use super::resources::{Node, Property, Resource, visual};
use super::sinks::Sink;
use super::stage::room_of;
use super::surroundings::{Surroundings, Tree};
use super::walk::{collect_own, entered, window_of};

enum Answer {
    Missed,
    Met,
    Taken(u64),
}

pub(super) fn taker(
    target: &Resource,
    window: u64,
    point: [f32; 2],
    moment: &Moment,
) -> Option<u64> {
    window_of(target).filter(|shown_in| shown_in.window == window)?;
    let root = target.reference(visual::OWN)?;
    let around = Surroundings::of_tree(Arc::new(Tree {
        root: root.clone(),
        room: room_of(window),
    }));
    match meet(root, &around, point, moment) {
        Answer::Taken(window) => Some(window),
        Answer::Missed | Answer::Met => None,
    }
}

fn meet(visual: &Node, around: &Surroundings, point: [f32; 2], moment: &Moment) -> Answer {
    let visual = visual.read();
    if visual.integer(visual::IS_UNTOUCHABLE) == Some(1) {
        return Answer::Missed;
    }
    let Some(here) = entered(&visual, around, moment) else {
        return Answer::Missed;
    };
    let shown = visual.tree();
    let below = shown.into_iter().chain(visual.children.iter().rev());
    let mut answers = below.map(|below| meet(below, &here, point, moment));
    let answer = answers
        .find(|answer| !matches!(answer, Answer::Missed))
        .unwrap_or_else(|| {
            if shown.is_none() && shows_at(&visual, &here, point, moment) {
                Answer::Met
            } else {
                Answer::Missed
            }
        });
    match (answer, sink_window(&visual)) {
        (Answer::Met, Some(window)) => Answer::Taken(window),
        (answer, _) => answer,
    }
}

fn shows_at(visual: &Resource, here: &Surroundings, point: [f32; 2], moment: &Moment) -> bool {
    let mut items = Vec::new();
    collect_own(visual, here, moment, &mut items);
    items
        .into_iter()
        .any(|item: Item| item.into_shape().covers(point))
}

fn sink_window(visual: &Resource) -> Option<u64> {
    match visual.properties.get(&visual::INPUT)? {
        Property::Object(object) => ObjectRef::downcast::<Sink>(object)?.mouse_window(),
        _ => None,
    }
}
