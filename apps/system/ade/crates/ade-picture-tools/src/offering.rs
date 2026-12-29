use std::sync::Arc;

use rikka_assist::{Kit, Result};
use rikka_tool::Function;

use crate::prompts::{SYSTEM, facts};
use crate::tool::{GUIDES, TOOLS};
use crate::tool_host::ToolHost;
use crate::tools;

pub static KIT: Kit = Kit::new("Picture")
    .about("Makes and edits layered pictures: draws illustrations, retouches photos, adjusts tone and color, applies effects, sets text, sorts the layers of a PSD, and saves to any picture format.")
    .instructions(SYSTEM)
    .tools(&TOOLS)
    .guides(&GUIDES)
    .facts(facts)
    .declarations(tools::declarations);

pub fn functions(host: &Arc<dyn ToolHost>) -> Result<Vec<Function>> {
    tools::declare(KIT.prepared()?, host)
}
