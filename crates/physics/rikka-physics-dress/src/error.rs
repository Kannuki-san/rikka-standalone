#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("nothing the figure wears is cloth")]
    Bare,

    #[error("there is no garment \"{0}\"")]
    UnknownGarment(String),

    #[error("there is no fastener \"{0}\"")]
    UnknownFastener(String),

    #[error(transparent)]
    Tailor(#[from] rikka_physics_tailor::Error),

    #[error(transparent)]
    Cloth(#[from] rikka_physics_cloth::Error),

    #[error(transparent)]
    Trial(#[from] rikka_physics_trial::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
