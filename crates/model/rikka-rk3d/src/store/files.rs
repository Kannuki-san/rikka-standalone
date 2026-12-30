use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::digest::Digest;
use crate::document::{
    Animation, AnimationChannel, AnimationTarget, Approval, Construction, Expression, Frames,
    Image, ImageFormat, KeyInterpolation, Material, Materials, MeshPlace, ModelInfo, Modifier,
    Part, PartDefinition, Pose,
};
use crate::key::Key;
use crate::mesh::{Mesh, MeshHeader, count};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModelFile {
    pub(crate) model: ModelInfo,
    pub(crate) entries: BTreeMap<String, Digest>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PosesFile {
    pub(crate) poses: BTreeMap<Key, Pose>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AnimationFile {
    pub(crate) name: String,
    pub(crate) looping: bool,
    pub(crate) channels: Vec<ChannelHeader>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ChannelHeader {
    pub(crate) key: Key,
    pub(crate) target: AnimationTarget,
    pub(crate) interpolation: KeyInterpolation,
    pub(crate) frames: u32,
}

impl AnimationFile {
    pub(crate) fn from_animation(animation: &Animation) -> AnimationFile {
        AnimationFile {
            name: animation.name.clone(),
            looping: animation.looping,
            channels: animation
                .channels
                .iter()
                .map(|channel| ChannelHeader {
                    key: channel.key.clone(),
                    target: channel.target.clone(),
                    interpolation: channel.interpolation,
                    frames: count(channel.frames.times.len()),
                })
                .collect(),
        }
    }

    pub(crate) fn without_counts(mut self) -> AnimationFile {
        for channel in &mut self.channels {
            channel.frames = 0;
        }
        self
    }

    pub(crate) fn with_frames<E>(
        self,
        mut frames: impl FnMut(&ChannelHeader) -> Result<Frames, E>,
    ) -> Result<Animation, E> {
        let channels = self.channels.into_iter().map(|header| {
            let frames = frames(&header)?;
            Ok(AnimationChannel {
                key: header.key,
                target: header.target,
                interpolation: header.interpolation,
                frames,
            })
        });
        Ok(Animation {
            name: self.name,
            looping: self.looping,
            channels: channels.collect::<Result<_, E>>()?,
        })
    }

    pub(crate) fn outline(self) -> Animation {
        let Ok(animation) = self.with_frames(|_| Ok::<_, Infallible>(Frames::default()));
        animation
    }
}

impl ChannelHeader {
    pub(crate) fn values(&self) -> u32 {
        let numbers = self.interpolation.numbers_per_frame(&self.target);
        self.frames.saturating_mul(numbers as u32)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ApprovalsFile {
    pub(crate) approvals: Vec<Approval>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExpressionsFile {
    pub(crate) expressions: Vec<Expression>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MaterialsFile {
    pub(crate) images: BTreeMap<Key, ImageHeader>,
    pub(crate) materials: BTreeMap<Key, Material>,
}

impl MaterialsFile {
    pub(crate) fn outline(self) -> Materials {
        let images = self.images.into_iter().map(|(key, header)| {
            let image = Image {
                name: header.name,
                format: header.format,
                bytes: Arc::default(),
            };
            (key, image)
        });
        Materials {
            images: images.collect(),
            materials: self.materials,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImageHeader {
    pub(crate) name: String,
    pub(crate) format: ImageFormat,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConstructionFile {
    pub(crate) cage: MeshHeader,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) modifiers: Vec<Modifier>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) built: Option<Digest>,
}

impl ConstructionFile {
    pub(crate) fn with_cage(self, cage: Mesh) -> Construction {
        Construction {
            cage,
            modifiers: self.modifiers,
            built: self.built,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PartFile {
    pub(crate) part: PartDefinition,
    pub(crate) mesh: MeshHeader,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) construction: Option<ConstructionFile>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) levels: BTreeMap<Key, MeshHeader>,
}

impl PartFile {
    pub(crate) fn shown(self) -> PartFile {
        PartFile {
            construction: None,
            levels: BTreeMap::new(),
            ..self
        }
    }

    pub(crate) fn mesh_places(&self) -> impl Iterator<Item = MeshPlace> + '_ {
        std::iter::once(MeshPlace::Shown)
            .chain(self.construction.iter().map(|_| MeshPlace::Cage))
            .chain(self.levels.keys().cloned().map(MeshPlace::Level))
    }

    pub(crate) fn outline(self) -> Part {
        Part {
            definition: self.part,
            mesh: self.mesh.outline(),
            construction: self.construction.map(|held| {
                let cage = held.cage.clone().outline();
                held.with_cage(cage)
            }),
            levels: self
                .levels
                .into_iter()
                .map(|(level, header)| (level, header.outline()))
                .collect(),
        }
    }

    /// Whether both describe the same meshes, whatever else differs.
    pub(crate) fn has_meshes_of(&self, other: &PartFile) -> bool {
        let cage = |file: &PartFile| file.construction.as_ref().map(|held| held.cage.clone());
        self.mesh == other.mesh && self.levels == other.levels && cage(self) == cage(other)
    }
}
