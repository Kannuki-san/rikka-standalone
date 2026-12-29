use std::sync::Arc;

use serde_json::Value;

use crate::access::Access;
use crate::handler::{Answer, Handler};
use crate::progress::Progress;
use crate::tool::Tool;

type Judge = Arc<dyn Fn(&Value) -> Access + Send + Sync>;

#[derive(Clone)]
pub struct Function {
    tool: Tool,
    handler: Arc<dyn Handler>,
    lasting: bool,
    judge: Judge,
}

impl Function {
    /// A function whose every call [acts](Access::Acts) until it is given another access.
    #[must_use]
    pub fn new(tool: Tool, handler: impl Handler) -> Function {
        Function {
            tool,
            handler: Arc::new(handler),
            lasting: false,
            judge: Arc::new(|_| Access::Acts),
        }
    }

    /// The same function under another declaration.
    #[must_use]
    pub fn declared_as(self, tool: Tool) -> Function {
        Function { tool, ..self }
    }

    /// The same function answered by another handler.
    #[must_use]
    pub fn handled_by(self, handler: impl Handler) -> Function {
        Function {
            handler: Arc::new(handler),
            ..self
        }
    }

    #[must_use]
    pub fn with_access(self, access: Access) -> Function {
        self.with_access_by(move |_| access)
    }

    /// Lets `judge` tell each call's access from its input.
    #[must_use]
    pub fn with_access_by(
        mut self,
        judge: impl Fn(&Value) -> Access + Send + Sync + 'static,
    ) -> Function {
        self.judge = Arc::new(judge);
        self
    }

    #[must_use]
    pub fn access(&self, input: &Value) -> Access {
        (self.judge)(input)
    }

    #[must_use]
    pub fn survives_compaction(mut self) -> Function {
        self.lasting = true;
        self
    }

    #[must_use]
    pub fn name(&self) -> &str {
        self.tool.name()
    }

    #[must_use]
    pub fn tool(&self) -> &Tool {
        &self.tool
    }

    #[must_use]
    pub fn is_lasting(&self) -> bool {
        self.lasting
    }

    pub fn call(&self, input: Value) -> Answer {
        self.handler.call(input)
    }

    pub fn call_reporting(&self, input: Value, progress: Progress) -> Answer {
        self.handler.call_reporting(input, progress)
    }
}

impl std::fmt::Debug for Function {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Function")
            .field("name", &self.tool.name())
            .field("lasting", &self.lasting)
            .finish_non_exhaustive()
    }
}
