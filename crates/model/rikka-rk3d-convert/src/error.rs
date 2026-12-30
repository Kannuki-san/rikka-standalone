/// Why a document and a model cannot be turned into each other.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Document(#[from] rikka_rk3d::Error),
    #[error(transparent)]
    Edit(#[from] rikka_rk3d::EditError),
    #[error(transparent)]
    Model(#[from] rikka_model_core::Error),
    #[error("the model has no mesh")]
    NoMesh,
    #[error("the model shows no clothes the body lacks")]
    NothingNew,
}

impl From<Error> for rikka_model_core::Error {
    fn from(error: Error) -> rikka_model_core::Error {
        match error {
            Error::Model(error) => error,
            error => rikka_model_core::Error::Damaged(error.to_string()),
        }
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
