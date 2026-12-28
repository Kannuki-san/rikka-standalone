use rikka_android_session::Question;

/// What the desktop does for apps that takes windows of its own.
pub trait Desk: std::fmt::Debug + Send + Sync + 'static {
    /// Asks the person and waits for the answer: the numbers of what they
    /// picked, or nothing if they turned away.
    fn ask(&self, question: &Question) -> Vec<usize>;

    /// Opens an address no app has for its own.
    fn open(&self, address: &str) -> std::io::Result<()>;
}
