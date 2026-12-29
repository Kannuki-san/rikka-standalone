/// What a call does, which decides when it may run among the other calls of an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Access {
    /// Changes nothing another call could notice, so neighbouring reads run side by side.
    Reads,
    /// Edits files. Later calls that act rely on it: they are not run when it fails.
    Edits,
    /// Anything else, such as a command. It runs alone, in its turn.
    Acts,
}
