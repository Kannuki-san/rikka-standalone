use std::sync::Arc;

use rikka_assist::{Kit, Params, Prepared, Result};
use rikka_assist_steps::kind::{choice, flag, integer, number, text, texts, triple};
use rikka_assist_steps::schema as steps_schema;
use rikka_physics_tailor::Quality;
use rikka_physics_trial::Act;
use rikka_prompt::Facts;
use rikka_tool::{Function, Schema};

use crate::kind::{anchors, sight, texture_slot, wanted};
use crate::order::{Drawn, Listing, ModeName, Start, Travel};
use crate::parse;
use crate::steps::STEPS;
use crate::tool::{GUIDES, TOOLS, Tool, ToolHost};

const SYSTEM: &str = include_str!("../../../prompts/modeler/system.md");

pub static KIT: Kit = Kit::new("Modeler")
    .about("Models 3D figures, clothes, hair and props in Rikka's 3D format: shape, fit, rig, paint with shader layers, work after reference pictures, check, and make clothes that button, zip and come off.")
    .instructions(SYSTEM)
    .tools(&TOOLS)
    .guides(&GUIDES)
    .facts(facts)
    .declarations(declarations);

fn facts(facts: &mut Facts) -> rikka_prompt::Result<()> {
    let slots = rikka_model_core::PartSlot::ALL.map(rikka_model_core::PartSlot::id);
    facts.set("slots", slots.join(", "));
    facts.set("shader_library", ade_shaders::library());
    Ok(())
}

pub fn functions(host: &Arc<dyn ToolHost>) -> Result<Vec<Function>> {
    Ok(declarations(KIT.prepared()?)?
        .into_iter()
        .zip(Tool::ALL)
        .map(|(declared, tool)| {
            rikka_assist::function(
                declared,
                parse::reading(tool),
                Arc::clone(host),
                |host, order, _| host.handle(order),
            )
        })
        .collect())
}

fn declarations(prepared: &Prepared) -> Result<Vec<rikka_tool::Tool>> {
    prepared.declare(&Tool::ALL, params)
}

fn view() -> Vec<(&'static str, Schema)> {
    vec![
        ("from", Schema::any_of([sight(), Schema::array(sight())])),
        ("mode", choice(ModeName::NAMES)),
        ("bone", text()),
        ("parts", texts()),
        ("outfit", text()),
        ("pose", text()),
        ("moving", choice(Act::ALL.map(Act::name))),
        ("frames", integer()),
        ("at", triple()),
        ("height", number()),
        ("grid", Schema::any_of([flag(), number()])),
        ("reference", text()),
        ("opacity", number()),
        ("compare", flag()),
        ("width", integer()),
        ("uv", text()),
        ("slot", texture_slot()),
    ]
}

fn view_after() -> Schema {
    let shown = view()
        .into_iter()
        .fold(Schema::object(), |shown, (name, schema)| {
            shown.optional(name, schema)
        });
    Schema::any_of([flag(), shown.closed()])
}

fn sections() -> Schema {
    Schema::object()
        .param("axis", choice(["x", "y", "z"]))
        .optional("at", Schema::array(number()))
        .optional("count", integer())
        .closed()
}

fn params(tool: Tool) -> Params {
    match tool {
        Tool::Model => Params::new()
            .optional("part", text())
            .optional("list", choice(Listing::NAMES)),
        Tool::Measure => Params::new()
            .needed("part", text())
            .optional("where", wanted())
            .optional("sections", sections())
            .optional("points", flag())
            .optional("rims", flag())
            .optional("pieces", flag())
            .optional("to", text())
            .optional("pose", text()),
        Tool::View => view()
            .into_iter()
            .fold(Params::new(), |params, (name, schema)| {
                params.optional(name, schema)
            }),
        Tool::Check => Params::new()
            .optional("parts", texts())
            .optional("outfits", texts())
            .optional("poses", texts())
            .optional("moving", flag()),
        Tool::Wear => Params::new()
            .optional("outfit", text())
            .optional("act", choice(Act::ALL.map(Act::name)))
            .optional("undo", texts())
            .optional("take_off", texts())
            .optional("draw", choice(Drawn::NAMES))
            .optional("from", Schema::any_of([sight(), Schema::array(sight())]))
            .optional("frames", integer())
            .optional("at", triple())
            .optional("height", number())
            .optional("width", integer())
            .optional("quality", choice(Quality::ALL.map(Quality::name))),
        Tool::Edit => Params::new()
            .needed("name", text())
            .needed("steps", steps_schema(STEPS))
            .optional("view", view_after()),
        Tool::Reference => Params::new()
            .needed("reference", text())
            .optional("path", text())
            .optional("from", sight())
            .optional("anchors", anchors())
            .optional("remove", flag()),
        Tool::History => Params::new()
            .needed("action", choice(Travel::NAMES))
            .optional("steps", integer())
            .optional("index", integer())
            .optional("to", integer())
            .optional("part", text()),
        Tool::New => Params::new()
            .needed("path", text())
            .needed("name", text())
            .optional("body", choice(Start::NAMES))
            .optional("kind", choice(["character", "prop"])),
        Tool::Open => Params::new()
            .needed("path", text())
            .optional("outfit", text())
            .optional("discard", flag())
            .optional("salvage", flag()),
        Tool::Save => Params::new()
            .optional("path", text())
            .optional("anyway", flag()),
        Tool::Export => Params::new()
            .needed("path", text())
            .needed("material", text())
            .optional("slot", texture_slot()),
    }
}
