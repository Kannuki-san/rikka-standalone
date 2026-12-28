#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Contrast {
    Large,
    Body,
}

impl Contrast {
    #[must_use]
    pub const fn ratio(self) -> f32 {
        match self {
            Contrast::Large => 3.0,
            Contrast::Body => 4.5,
        }
    }
}
