const SMOKE_STEPS: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Full,
    Smoke,
}

impl Size {
    pub(crate) fn pick<T>(self, full: T, smoke: T) -> T {
        match self {
            Self::Full => full,
            Self::Smoke => smoke,
        }
    }

    pub(crate) fn steps(self, steps: u32) -> u32 {
        self.pick(steps, steps.min(SMOKE_STEPS))
    }
}
