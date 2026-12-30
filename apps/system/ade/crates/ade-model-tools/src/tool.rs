use std::future::Future;
use std::pin::Pin;

use rikka_assist::{Guide, KitTool, guides, kit_tools};
use rikka_tool::Reply;

use crate::order::Order;

pub type ToolResponse = Pin<Box<dyn Future<Output = Result<Reply, String>> + Send>>;

pub trait ToolHost: Send + Sync + 'static {
    fn handle(&self, order: Order) -> ToolResponse;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tool {
    Model,
    Measure,
    View,
    Check,
    Wear,
    Edit,
    Reference,
    History,
    New,
    Open,
    Save,
    Export,
}

pub(crate) static TOOLS: [KitTool; 12] = kit_tools! {
    "../../../prompts/modeler";
    "model": ReadOnly ["part", "list"];
    "measure": ReadOnly ["part"];
    "view": ReadOnly ["mode", "pose"];
    "check": ReadOnly ["parts"];
    "wear": ReadOnly ["act"];
    "edit": Additive ["name"];
    "reference": Additive ["reference"];
    "history": Additive ["action"];
    "new": Destructive ["name"];
    "open": Destructive ["path"];
    "save": Destructive ["path"];
    "export": Destructive ["path"];
};

pub(crate) static GUIDES: [Guide; 7] = guides! {
    "../../../prompts/modeler";
    "shapes": "forms, editing surfaces, hair, how dense meshes should be";
    "clothes": "layers, fitting, clearing what sinks in, skirts, outfits";
    "cloth": "clothes that hang, open and come off: fabric, holds, elastics, openings, buttons, zippers and belts";
    "rigging": "bones, weights, swinging parts, poses, morphs and expressions";
    "painting": "materials, UV maps, every kind of paint layer";
    "shaders": "painting a surface with code: fabric, leather, skin, wear, and every function there is";
    "references": "working after pictures: hanging, comparing, projecting";
};

impl Tool {
    pub(crate) const ALL: [Tool; 12] = [
        Tool::Model,
        Tool::Measure,
        Tool::View,
        Tool::Check,
        Tool::Wear,
        Tool::Edit,
        Tool::Reference,
        Tool::History,
        Tool::New,
        Tool::Open,
        Tool::Save,
        Tool::Export,
    ];

    pub(crate) fn stem(self) -> &'static str {
        TOOLS[self as usize].stem
    }
}
