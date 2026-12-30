use std::fmt::Write as _;

use rikka_rk3d::{Closure, ElementRef, Fabric, Garment, HoldTo, Holding, NaturalShape, Sliders};

use crate::listed;

fn fabric(fabric: &Fabric) -> String {
    match fabric.name() {
        Some(name) => name.to_owned(),
        None => format!(
            "{} kg/m², {} mm thick, stretch {} N/m, bend {} Nm, friction {}, damping {}",
            fabric.weight,
            fabric.thickness * 1000.0,
            fabric.stretch,
            fabric.bend,
            fabric.friction,
            fabric.damping
        ),
    }
}

fn closure(closure: &Closure) -> String {
    let sides = |one: &ElementRef, other: &ElementRef| format!("{one} and {other}");
    match closure {
        Closure::Button { on, hole } => {
            format!("button at {:.2} of {}", on.at, sides(&on.path, &hole.path))
        }
        Closure::Snap {
            sides: [one, other],
        } => format!("snap at {:.2} of {}", one.at, sides(&one.path, &other.path)),
        Closure::Hook { on, eye } => {
            format!("hook at {:.2} of {}", on.at, sides(&on.path, &eye.path))
        }
        Closure::Zipper { opening, sliders } => format!(
            "zipper along {opening} with {}",
            match sliders {
                Sliders::One => "one slider",
                Sliders::Two => "two sliders",
            }
        ),
        Closure::Tape {
            sides: [one, other],
        } => format!("tape between {}", sides(one, other)),
        Closure::Buckle {
            strap,
            buckle,
            holes,
            hole,
        } => format!(
            "buckle on {} with strap {strap}, hole {hole} of {}",
            buckle.path,
            holes.len()
        ),
        Closure::Lacing { eyelets, .. } => format!("lacing of {} pairs", eyelets.len()),
        Closure::Tie {
            ends: [one, other], ..
        } => format!("tie of {}", sides(one, other)),
    }
}

pub(crate) fn describe_cloth(garment: &Garment) -> String {
    let mut text = format!("\nCloth: {}", fabric(&garment.fabric));
    for (region, other) in &garment.fabrics {
        let _ = write!(text, ", {region} {}", fabric(other));
    }
    match &garment.natural {
        NaturalShape::Modelled => {}
        NaturalShape::Posed { pose } => {
            let _ = write!(text, "; natural as in pose {pose}");
        }
        NaturalShape::Pattern { uv_map, size } => {
            let _ = write!(text, "; natural as UV map {uv_map} of {size} m");
        }
    }
    let holds = garment.holds.iter().map(|hold| {
        let to = match &hold.to {
            HoldTo::Body => "the body".to_owned(),
            HoldTo::Part { part } => part.to_string(),
        };
        let how = match hold.how {
            Holding::Fixed => "fixed".to_owned(),
            Holding::Clinging { pressure, peel } => {
                format!("clinging with {pressure}, off at {peel} N/m²")
            }
        };
        format!("{} ({how} to {to})", hold.key)
    });
    let _ = write!(text, "\nHolds: {}", listed(holds));
    if !garment.elastics.is_empty() {
        let elastics = garment.elastics.iter().map(|elastic| {
            format!(
                "{} (along {}, to {:.2} of its length, {} N)",
                elastic.key, elastic.path, elastic.relaxed, elastic.tension
            )
        });
        let _ = write!(text, "\nElastics: {}", listed(elastics));
    }
    if !garment.openings.is_empty() {
        let openings = garment.openings.iter().map(|opening| {
            let [over, under] = &opening.edges;
            format!("{} ({over} over {under})", opening.key)
        });
        let _ = write!(text, "\nOpenings: {}", listed(openings));
    }
    for fastener in &garment.fasteners {
        let _ = write!(
            text,
            "\n- fastener {} \"{}\": {}",
            fastener.key,
            fastener.name,
            closure(&fastener.closure)
        );
        if let Some(strength) = fastener.strength {
            let _ = write!(text, ", tears at {strength} N");
        }
    }
    text
}
