use std::fmt::Write as _;

use ade_model_edit::{Side, SightFrom};
use ade_model_tools::{Drawn, ViewOrder, WearOrder};
use ade_model_view::{Moment, Staged, Subject};
use glam::Vec3;
use rikka_model::Bounds;
use rikka_physics_dress::{Dressed, Fit, Place, Quality};
use rikka_physics_trial::{Act, Hands, Trial};
use rikka_rk3d::{ElementRef, PartRef};
use rikka_tool::Reply;

use crate::activity::{Activity, Look};
use crate::view::{Sight, sheet, shots};
use crate::workshop::Desk;
use crate::{Told, listed, place, words};

const FRAMES: usize = 6;
const MOST_FRAMES: usize = 16;
const SETTLING: usize = 45;
const BETWEEN: usize = 24;
const AFTER_UNDOING: usize = 75;
const DRAWING: usize = 210;
const FALLING: usize = 60;
const SAMPLED: usize = 6;
const DRAWING_SPEED: f32 = 0.45;
const ARMS_REACH: f32 = 0.3;
const OFF_BELOW: f32 = 0.3;
const OFF_AWAY: f32 = 0.35;
const HARMLESS: f32 = 0.002;

enum Doing {
    Settle,
    Act(Act),
    Undo(ElementRef),
    Rest,
    TakeOff(PartRef),
    Fall,
}

impl Doing {
    fn told_as(&self) -> Option<String> {
        match self {
            Doing::Settle => Some("Standing".to_owned()),
            Doing::Act(act) => Some(format!("At worst during {}", act.name())),
            Doing::Rest => Some("With everything undone".to_owned()),
            Doing::Undo(_) | Doing::TakeOff(_) | Doing::Fall => None,
        }
    }
}

struct Turn {
    doing: Doing,
    steps: usize,
}

#[derive(Default)]
struct Worst(Vec<Fit>);

impl Worst {
    fn take(&mut self, fits: Vec<Fit>) {
        if self.0.is_empty() {
            self.0 = fits;
            return;
        }
        for (worst, fit) in self.0.iter_mut().zip(fits) {
            worst.stretch = worst.stretch.max(fit.stretch);
            let deeper = |one: &Option<(f32, Place)>, other: &Option<(f32, Place)>| {
                other.is_some_and(|other| one.is_none_or(|one| other.0 > one.0))
            };
            if deeper(&worst.most_stretched, &fit.most_stretched) {
                worst.most_stretched = fit.most_stretched;
            }
            if deeper(&worst.sunk, &fit.sunk) {
                worst.sunk = fit.sunk;
            }
            if fit.hem_rise.abs() > worst.hem_rise.abs() {
                worst.hem_rise = fit.hem_rise;
            }
            worst.slid = worst.slid.max(fit.slid);
            worst.ends = fit.ends;
        }
    }
}

fn near(held: &Place) -> String {
    let bone = held.near.map_or("nothing", |bone| bone.name());
    format!("{} near {bone}", place(held.rest))
}

fn told(fit: &Fit) -> String {
    let mut text = format!(
        "\n- {}: threads {:.0} % longer than natural",
        fit.garment,
        (fit.stretch - 1.0) * 100.0
    );
    if let Some((most, at)) = &fit.most_stretched {
        let _ = write!(
            text,
            ", at most {:.0} % at {}",
            (most - 1.0) * 100.0,
            near(at)
        );
    }
    let way = if fit.hem_rise < 0.0 { "sank" } else { "rose" };
    let _ = write!(
        text,
        "; its hem {way} {:.1} cm against the hips; it slid {:.1} cm along the body",
        fit.hem_rise.abs() * 100.0,
        fit.slid * 100.0
    );
    if let Some((depth, at)) = fit.sunk.filter(|(depth, _)| *depth > HARMLESS) {
        let _ = write!(
            text,
            "; {:.1} mm inside the body at {}",
            depth * 1000.0,
            near(&at)
        );
    }
    text
}

fn whether_off(fit: &Fit, height: f32) -> String {
    let [top, bottom] = &fit.ends;
    let is_off = top.now.y < OFF_BELOW * height || fit.slid > OFF_AWAY * height;
    match is_off {
        true => format!("\n- {} came off.", fit.garment),
        false => format!(
            "\n- {} did not come off: it reaches from {:.2} m down to {:.2} m, and its top hangs near {}. Its threads are {:.0} % longer than natural there at most.",
            fit.garment,
            top.now.y,
            bottom.now.y,
            top.near.map_or("nothing", |bone| bone.name()),
            fit.most_stretched.map_or(0.0, |(most, _)| most - 1.0) * 100.0
        ),
    }
}

fn turns(order: &WearOrder) -> Vec<Turn> {
    let turn = |doing, steps| Turn { doing, steps };
    let mut turns = vec![turn(Doing::Settle, SETTLING)];
    if let Some(act) = order.act {
        let steps = (act.seconds() * Trial::RATE) as usize;
        turns.push(turn(Doing::Act(act), steps));
    }
    for fastener in &order.undo {
        turns.push(turn(Doing::Undo(fastener.clone()), BETWEEN));
    }
    if !order.undo.is_empty() {
        turns.push(turn(Doing::Rest, AFTER_UNDOING));
    }
    for part in &order.take_off {
        turns.push(turn(Doing::TakeOff(part.clone()), DRAWING));
        turns.push(turn(Doing::Fall, FALLING));
    }
    turns
}

struct Fitting<'o> {
    order: &'o WearOrder,
    turns: &'o [Turn],
    count: usize,
    text: String,
}

impl Fitting<'_> {
    fn begin(&self, dressed: &mut Dressed, doing: &Doing) -> Told<()> {
        if matches!(doing, Doing::Undo(_) | Doing::TakeOff(_)) {
            dressed.begin(Act::Stand).map_err(words)?;
        }
        match doing {
            Doing::Act(act) => dressed.begin(*act).map_err(words)?,
            Doing::Undo(fastener) => dressed.fasten(&fastener.to_string(), None).map_err(words)?,
            Doing::TakeOff(part) => {
                let forward = dressed.trial().forward();
                let way = match self.order.draw {
                    Drawn::Down => Some(Vec3::NEG_Y),
                    Drawn::Up => Some(Vec3::Y),
                    Drawn::Back => Some((Vec3::NEG_Y - forward).normalize()),
                    Drawn::Not => None,
                };
                let name = part.to_string();
                dressed.release(&name).map_err(words)?;
                if let Some(way) = way {
                    dressed.draw(&name, way * DRAWING_SPEED).map_err(words)?;
                }
            }
            Doing::Fall => dressed.let_go(),
            Doing::Settle => dressed.begin(Act::Stand).map_err(words)?,
            Doing::Rest => {}
        }
        Ok(())
    }

    fn play(&mut self, dressed: &mut Dressed, see: &mut dyn FnMut(Moment<'_>)) -> Told<()> {
        let total: usize = self.turns.iter().map(|turn| turn.steps).sum();
        let (mut step, mut seen) = (0, 0);
        for turn in self.turns {
            self.begin(dressed, &turn.doing)?;
            let title = turn.doing.told_as();
            let mut worst = Worst::default();
            let settles = !matches!(turn.doing, Doing::Act(_));
            for own in 1..=turn.steps {
                dressed.step(&Hands::default()).map_err(words)?;
                step += 1;
                let is_last = own == turn.steps;
                if title.is_some() && (is_last || (!settles && own % SAMPLED == 0)) {
                    worst.take(dressed.fits().map_err(words)?);
                }
                if step * self.count / total > seen {
                    seen += 1;
                    see(Moment::Dressed(dressed));
                }
            }
            if let Some(title) = title {
                let _ = write!(self.text, "\n{title}:");
                for fit in &worst.0 {
                    self.text.push_str(&told(fit));
                }
            }
            if matches!(turn.doing, Doing::Settle) || matches!(turn.doing, Doing::Act(_)) {
                self.tell_strains(dressed)?;
            }
        }
        if !self.order.take_off.is_empty() {
            let height = dressed.trial().height();
            self.text.push_str("\nAfter taking off:");
            let named: Vec<String> = self
                .order
                .take_off
                .iter()
                .map(ToString::to_string)
                .collect();
            for fit in dressed.fits().map_err(words)? {
                if named.contains(&fit.garment) {
                    self.text.push_str(&whether_off(&fit, height));
                }
            }
        }
        Ok(())
    }

    fn tell_strains(&mut self, dressed: &Dressed) -> Told<()> {
        let strains = dressed.strains().map_err(words)?;
        let held = dressed
            .fasteners()
            .iter()
            .zip(strains)
            .map(|(held, strain)| match strain.torn > 0.0 {
                true => format!("{} tore open", held.name),
                false => format!("{} bears {:.1} N", held.name, strain.load),
            });
        let held = listed(held);
        if !dressed.fasteners().is_empty() {
            let _ = write!(self.text, "\nFasteners: {held}.");
        }
        Ok(())
    }
}

impl Desk {
    pub(crate) fn wear(&mut self, order: &WearOrder) -> Told<Reply> {
        let count = order.frames.unwrap_or(FRAMES);
        if count > MOST_FRAMES {
            return Err(format!("`frames` is {count}; at most {MOST_FRAMES} fit"));
        }
        let mut subject = Subject::new(self.document()?);
        subject.outfit = self.outfit(order.outfit.as_ref())?;
        let staged = Staged::new(&subject)?;
        let model = staged
            .rehearsal()
            .map(|rehearsal| std::sync::Arc::clone(rehearsal.model()))
            .ok_or("nothing is shown")?;
        let quality = order.quality.unwrap_or(Quality::Medium);
        let compute = self.studio()?.compute().clone();
        let mut dressed = Dressed::new(&compute, model, quality)
            .map_err(|error| format!("{error}; `cloth.set` makes a part cloth"))?;
        let sight = match order.from[..] {
            [] => SightFrom::from(Side::Quarter),
            [sight] => sight,
            _ => return Err("give one `from`".to_owned()),
        };
        let mut seen = staged.bounds();
        if order.act == Some(Act::RaiseArms) {
            seen = seen.union(Bounds {
                min: seen.min,
                max: seen.max + Vec3::Y * ARMS_REACH,
            });
        }
        let turns = turns(order);
        let total: usize = turns.iter().map(|turn| turn.steps).sum();
        let sights: Vec<Sight> = (1..=count.max(1))
            .map(|frame| {
                let step = (frame * total).div_ceil(count.max(1));
                Sight {
                    label: format!("{:.1} s", step as f32 / Trial::RATE),
                    turn: sight.turn(),
                }
            })
            .collect();
        let look = ViewOrder {
            at: order.at,
            height: order.height,
            width: order.width,
            ..ViewOrder::default()
        };
        let (shots, columns) = shots(&look, &sights, seen, None)?;
        let shot = shots[0];
        self.tell(Activity::Looks(Box::new(Look {
            subject,
            shots: vec![shot],
            act: order.act,
        })));
        let mut fitting = Fitting {
            order,
            turns: &turns,
            count,
            text: format!("Cloth: {}.", listed(dressed.garments())),
        };
        if count == 0 {
            fitting.play(&mut dressed, &mut |_| {})?;
            return Ok(Reply::new(fitting.text));
        }
        let pictures = self
            .studio()?
            .film(staged, &shot, |see| fitting.play(&mut dressed, see))?;
        let labels = sights.into_iter().map(|sight| sight.label);
        sheet(
            pictures.into_iter().zip(labels).collect(),
            columns,
            fitting.text,
        )
    }
}
