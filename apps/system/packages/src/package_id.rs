use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct PackageId {
    pub(crate) source: Option<Arc<str>>,
    pub(crate) attribute: String,
}

impl PackageId {
    pub(crate) fn nixpkgs(attribute: impl Into<String>) -> Self {
        Self {
            source: None,
            attribute: attribute.into(),
        }
    }

    pub(crate) fn from_source(source: impl Into<Arc<str>>, attribute: impl Into<String>) -> Self {
        Self {
            source: Some(source.into()),
            attribute: attribute.into(),
        }
    }
}
