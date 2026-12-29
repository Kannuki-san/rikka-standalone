use std::sync::Arc;
use std::time::Instant;

use crate::attachment::Attachment;
use crate::side_effect::SideEffect;
use ade_tools::{ChangeSet, CommandEffect};
use rikka_llm::Value;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Call {
    id: Arc<str>,
    tool: Arc<str>,
    input: Arc<Value>,
    #[serde(default)]
    output: Option<Arc<str>>,
    #[serde(default)]
    failed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    detail: Option<Arc<SideEffect>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    loaded: Vec<Arc<str>>,
    #[serde(skip)]
    pictured: Vec<Attachment>,
    #[serde(skip)]
    displayed: Vec<Attachment>,
    #[serde(skip)]
    running_since: Option<Instant>,
    #[serde(skip)]
    awaited: Option<u64>,
    #[serde(skip)]
    revision: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CallResult {
    pub output: Arc<str>,
    pub failed: bool,
    pub detail: Option<Arc<SideEffect>>,
    /// What the changes of a command that still runs will arrive under.
    pub awaited: Option<u64>,
    pub pictured: Vec<Attachment>,
    pub displayed: Vec<Attachment>,
    pub loaded: Vec<Arc<str>>,
}

impl Call {
    pub(crate) fn new(id: Arc<str>, tool: Arc<str>, input: Arc<Value>) -> Call {
        Call {
            id,
            tool,
            input,
            output: None,
            failed: false,
            detail: None,
            loaded: Vec::new(),
            pictured: Vec::new(),
            displayed: Vec::new(),
            running_since: Some(Instant::now()),
            awaited: None,
            revision: 0,
        }
    }

    pub(crate) fn set_result(&mut self, result: CallResult) {
        self.output = Some(result.output);
        self.failed = result.failed;
        self.detail = result.detail;
        self.pictured = result.pictured;
        self.displayed = result.displayed;
        self.loaded = result.loaded;
        self.running_since = None;
        self.awaited = result.awaited;
    }

    pub(crate) fn awaits(&self, command: u64) -> bool {
        self.awaited == Some(command)
    }

    pub(crate) fn place_changes(&mut self, changes: &ChangeSet) {
        self.awaited = None;
        self.revision += 1;
        let effect = CommandEffect {
            log: self.detail().and_then(SideEffect::output_log).cloned(),
            awaited: None,
            changes: changes.clone(),
        };
        self.detail = (!effect.is_empty()).then(|| Arc::new(SideEffect::Command(effect)));
    }

    pub(crate) fn picture(&mut self, picture: Attachment) {
        self.pictured.push(picture);
    }

    pub(crate) fn display(&mut self, picture: Attachment) {
        self.displayed.push(picture);
    }

    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    #[must_use]
    pub fn tool(&self) -> &str {
        &self.tool
    }

    #[must_use]
    pub fn input(&self) -> &Value {
        &self.input
    }

    #[must_use]
    pub fn output(&self) -> Option<&str> {
        self.output.as_deref()
    }

    #[must_use]
    pub fn detail(&self) -> Option<&SideEffect> {
        self.detail.as_deref()
    }

    /// Counts the times [`detail`](Call::detail) changed after the call was answered.
    #[must_use]
    pub fn revision(&self) -> u32 {
        self.revision
    }

    #[must_use]
    pub fn displayed(&self) -> &[Attachment] {
        &self.displayed
    }

    pub(crate) fn pictured(&self) -> &[Attachment] {
        &self.pictured
    }

    pub(crate) fn loaded(&self) -> &[Arc<str>] {
        &self.loaded
    }

    #[must_use]
    pub fn is_failed(&self) -> bool {
        self.failed
    }

    #[must_use]
    pub fn is_running(&self) -> bool {
        self.output.is_none()
    }

    #[must_use]
    pub fn running_since(&self) -> Option<Instant> {
        self.running_since
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallSketch {
    tool: Arc<str>,
    running: bool,
    awaited: Option<u64>,
}

impl CallSketch {
    pub(crate) fn new(call: &Call) -> CallSketch {
        CallSketch {
            tool: Arc::clone(&call.tool),
            running: call.is_running(),
            awaited: call.awaited,
        }
    }

    pub(crate) fn awaits(&self, command: u64) -> bool {
        self.awaited == Some(command)
    }

    #[must_use]
    pub fn tool(&self) -> &str {
        &self.tool
    }

    #[must_use]
    pub fn is_running(&self) -> bool {
        self.running
    }
}
