use rikka_assist::{Guide, KitTool, guides, kit_tools};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Tool {
    Document,
    View,
    Measure,
    Edit,
    Material,
    History,
    Fonts,
    Open,
    New,
    Save,
    Close,
}

pub(crate) static TOOLS: [KitTool; 11] = kit_tools! {
    "../../../prompts/picture";
    "document": ReadOnly ["document"];
    "view": ReadOnly ["document", "region"];
    "measure": ReadOnly ["document"];
    "edit": Additive ["name"];
    "material": Additive ["name"];
    "history": Additive ["action"];
    "fonts": ReadOnly ["search"];
    "open": Additive ["path"];
    "new": Additive ["name"];
    "save": Destructive ["path"];
    "close": Destructive ["document"];
};

pub(crate) static GUIDES: [Guide; 5] = guides! {
    "../../../prompts/picture";
    "effects": "every effect of `adjust` with its parameters";
    "retouching": "the order and limits of a good photo edit";
    "drawing": "graphics, text and placed pictures";
    "illustration": "characters and scenes, and splitting a picture into parts";
    "shaders": "painting with code: light, texture, materials, and every function there is";
};

impl Tool {
    pub(crate) const ALL: [Tool; 11] = [
        Tool::Document,
        Tool::View,
        Tool::Measure,
        Tool::Edit,
        Tool::Material,
        Tool::History,
        Tool::Fonts,
        Tool::Open,
        Tool::New,
        Tool::Save,
        Tool::Close,
    ];

    pub(crate) fn stem(self) -> &'static str {
        TOOLS[self as usize].stem
    }
}
