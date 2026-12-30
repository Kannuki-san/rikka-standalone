use crate::document::{ImageFormat, MeshPlace};
use crate::error::{Error, Result};
use crate::key::Key;
use crate::reference::{Owner, PartRef};

pub(crate) const MODEL: &str = "model.json";
pub(crate) const POSES: &str = "poses.json";
pub(crate) const APPROVALS: &str = "approvals.json";
pub(crate) const BODY: &str = "body/body.json";
pub(crate) const SKELETON: &str = "body/skeleton.json";
pub(crate) const EXPRESSIONS: &str = "body/expressions.json";

pub(crate) const JSON: &str = ".json";
const ARRAY: &str = ".bin";
const MOST_JSON_BYTES: u64 = 64 * 1024 * 1024;

pub(crate) fn check_document_size(path: &str, bytes: u64) -> Result<()> {
    match bytes <= MOST_JSON_BYTES {
        true => Ok(()),
        false => Err(Error::entry(path, "is larger than a document may be")),
    }
}

pub(crate) fn is_document(path: &str) -> bool {
    matches!(path, POSES | APPROVALS | BODY | SKELETON | EXPRESSIONS) || place(path).is_some()
}

/// Images are packed as they are; everything else is deflated.
pub(crate) fn is_deflated(path: &str) -> bool {
    path.ends_with(JSON) || path.ends_with(ARRAY)
}

pub(crate) fn animation(key: &Key) -> String {
    format!("animations/{key}/animation.json")
}

pub(crate) fn channel_folder(animation: &Key, channel: &Key) -> String {
    format!("animations/{animation}/channels/{channel}/")
}

pub(crate) fn frame_times(animation: &Key, channel: &Key) -> String {
    format!("{}times{ARRAY}", channel_folder(animation, channel))
}

pub(crate) fn frame_values(animation: &Key, channel: &Key) -> String {
    format!("{}values{ARRAY}", channel_folder(animation, channel))
}

pub(crate) fn owner_folder(owner: &Owner) -> String {
    match owner {
        Owner::Body => "body".to_owned(),
        Owner::Outfit(key) => format!("outfits/{key}"),
    }
}

pub(crate) fn outfit(key: &Key) -> String {
    format!("outfits/{key}/outfit.json")
}

pub(crate) fn materials(owner: &Owner) -> String {
    format!("{}/materials.json", owner_folder(owner))
}

pub(crate) fn image(owner: &Owner, key: &Key, format: ImageFormat) -> String {
    format!(
        "{}/images/{key}.{}",
        owner_folder(owner),
        format.extension()
    )
}

pub(crate) fn part(part: &PartRef) -> String {
    format!("{}/part.json", part_folder(part))
}

fn part_folder(part: &PartRef) -> String {
    format!("{}/parts/{}", owner_folder(&part.owner), part.part)
}

pub(crate) fn mesh_folder(part: &PartRef, mesh: &MeshPlace) -> String {
    let folder = part_folder(part);
    match mesh {
        MeshPlace::Shown => format!("{folder}/mesh/"),
        MeshPlace::Cage => format!("{folder}/cage/"),
        MeshPlace::Level(level) => format!("{folder}/levels/{level}/"),
    }
}

pub(crate) fn array(part: &PartRef, mesh: &MeshPlace, name: &str) -> String {
    format!("{}{name}{ARRAY}", mesh_folder(part, mesh))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    Animation(Key),
    Outfit(Key),
    Part(PartRef),
}

pub(crate) fn place(path: &str) -> Option<Place> {
    let steps: Vec<&str> = path.split('/').collect();
    let key = |text: &str| Key::new(text).ok();
    match steps[..] {
        ["animations", animation, "animation.json"] => key(animation).map(Place::Animation),
        ["outfits", outfit, "outfit.json"] => key(outfit)
            .filter(|key| !Owner::is_reserved(key))
            .map(Place::Outfit),
        ["body", "parts", part, "part.json"] => {
            Some(Place::Part(PartRef::new(Owner::Body, key(part)?)))
        }
        ["outfits", outfit, "parts", part, "part.json"] => {
            let owner = Owner::from(key(outfit)?);
            Some(Place::Part(PartRef::new(owner, key(part)?)))
        }
        _ => None,
    }
}
