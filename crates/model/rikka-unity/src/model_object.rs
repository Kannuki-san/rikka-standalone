use crate::hash::xxh64;

const ROOT: &str = "//RootNode/root";

#[derive(Clone, Copy, Debug)]
pub(crate) enum ModelObject {
    GameObject,
    Transform,
    SkinnedMeshRenderer,
    MeshRenderer,
}

impl ModelObject {
    pub(crate) fn id(self, path: &str) -> i64 {
        let (name, object) = match self {
            Self::GameObject => ("GameObject", ""),
            Self::Transform => ("Transform", "/Transform"),
            Self::SkinnedMeshRenderer => ("SkinnedMeshRenderer", "/SkinnedMeshRenderer"),
            Self::MeshRenderer => ("MeshRenderer", "/MeshRenderer"),
        };
        xxh64(format!("Type:{name}->{ROOT}{path}{object}0").as_bytes()) as i64
    }
}
