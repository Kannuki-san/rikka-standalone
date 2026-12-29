use super::Result;

impl Result {
    /// Nothing for a success, and everything else as an error.
    pub const fn ok(self) -> crate::Result<()> {
        match self.as_raw() {
            0 => Ok(()),
            _ => Err(self),
        }
    }
}

impl std::fmt::Display for Result {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = format!("{self:?}");
        let plain = name.strip_prefix("ERROR_").unwrap_or(&name);
        f.write_str(&plain.replace('_', " ").to_lowercase())
    }
}

impl std::error::Error for Result {}
