use std::path::Path;
use std::sync::Arc;

use animator_look::{Asset, Look};
use rikka_color_lookup::ColorLookup;
use rikka_gpu::{Filtering, Pixels, TextureFormat, TextureId};
use rikka_ies::IesProfile;
use rikka_image::Image;
use rikka_renderer::{Renderer, Uploads};
use rikka_renderer_3d::{
    LightProfileId, Panorama, PanoramaSun, TextureBinding, TextureKind, Three,
};
use rikka_sync::Mutex;
use rustc_hash::FxHashMap;

use crate::dressing::wake::Wake;

const MAX_ASSET_BYTES: u64 = 512 << 20;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Wanted {
    Texture { path: Asset, srgb: bool },
    Lookup(Asset),
    Panorama(Asset),
    Sun { path: Asset, threshold: u32 },
    Profile(Asset),
}

impl Wanted {
    fn path(&self) -> &Asset {
        match self {
            Self::Texture { path, .. }
            | Self::Lookup(path)
            | Self::Panorama(path)
            | Self::Sun { path, .. }
            | Self::Profile(path) => path,
        }
    }
}

#[derive(Clone, Debug)]
enum Loaded {
    Texture(TextureId),
    Sun(Option<PanoramaSun>),
    Profile(Arc<IesProfile>),
}

#[derive(Debug)]
enum Loading {
    Pending,
    Ready(Loaded),
    Failed(String),
    Reported,
}

#[derive(Debug)]
struct Shelved {
    loading: Loading,
    asked: u64,
    used: u64,
}

impl Shelved {
    fn is_pending(&self) -> bool {
        matches!(self.loading, Loading::Pending)
    }
}

type Shelf = Arc<Mutex<FxHashMap<Wanted, Shelved>>>;

#[derive(Debug, Default)]
pub(super) struct Assets {
    shelf: Shelf,
    uploads: Option<Uploads>,
    profiles: FxHashMap<Asset, Option<LightProfileId>>,
    frame: u64,
}

pub fn is_color_lookup(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("cube") || extension.eq_ignore_ascii_case("3dl")
    })
}

impl Assets {
    pub(super) fn begin(&mut self) {
        self.frame += 1;
    }

    pub(super) fn sweep(&mut self, look: &Look) {
        let frame = self.frame;
        let mut shelf = self.shelf.lock();
        let unused = shelf.extract_if(|wanted, shelved| {
            let is_idle = shelved.used != frame && !shelved.is_pending();
            let is_sun = matches!(wanted, Wanted::Sun { .. });
            is_idle && (is_sun || !look.names_asset(wanted.path()))
        });
        for (_, shelved) in unused {
            if let (Loading::Ready(Loaded::Texture(id)), Some(uploads)) =
                (shelved.loading, &self.uploads)
            {
                uploads.destroy(id);
            }
        }
    }

    pub(super) fn texture(
        &mut self,
        renderer: &Renderer,
        path: &str,
        kind: TextureKind,
        wake: &Wake,
        failures: &mut Vec<String>,
    ) -> Option<TextureBinding> {
        let path = Asset::new(path);
        let wanted = match is_color_lookup(Path::new(path.as_str())) {
            true => Wanted::Lookup(path),
            false => Wanted::Texture {
                path,
                srgb: kind == TextureKind::Colour,
            },
        };
        match self.fetch(renderer, wanted, wake, failures)? {
            Loaded::Texture(id) => Some(TextureBinding::new(id, Filtering::default())),
            Loaded::Sun(_) | Loaded::Profile(_) => None,
        }
    }

    pub(super) fn panorama(
        &mut self,
        renderer: &Renderer,
        path: &str,
        wake: &Wake,
        failures: &mut Vec<String>,
    ) -> Option<TextureId> {
        match self.fetch(renderer, Wanted::Panorama(Asset::new(path)), wake, failures)? {
            Loaded::Texture(id) => Some(id),
            Loaded::Sun(_) | Loaded::Profile(_) => None,
        }
    }

    pub(super) fn panorama_sun(
        &mut self,
        renderer: &Renderer,
        path: &str,
        threshold: f32,
        wake: &Wake,
        failures: &mut Vec<String>,
    ) -> Option<PanoramaSun> {
        let wanted = Wanted::Sun {
            path: Asset::new(path),
            threshold: threshold.to_bits(),
        };
        if self.is_finding_another_sun(&wanted) {
            wake.wait();
            return self.latest_sun(path);
        }
        match self.fetch(renderer, wanted, wake, failures) {
            Some(Loaded::Sun(sun)) => sun,
            Some(Loaded::Texture(_) | Loaded::Profile(_)) => None,
            None => self.latest_sun(path),
        }
    }

    fn is_finding_another_sun(&self, wanted: &Wanted) -> bool {
        let shelf = self.shelf.lock();
        !shelf.contains_key(wanted)
            && shelf.iter().any(|(other, shelved)| {
                matches!(other, Wanted::Sun { .. })
                    && other.path() == wanted.path()
                    && shelved.is_pending()
            })
    }

    fn latest_sun(&self, path: &str) -> Option<PanoramaSun> {
        let mut shelf = self.shelf.lock();
        let suns =
            shelf
                .iter_mut()
                .filter_map(|(wanted, shelved)| match (wanted, &shelved.loading) {
                    (Wanted::Sun { path: held, .. }, Loading::Ready(Loaded::Sun(sun)))
                        if held.as_str() == path =>
                    {
                        Some((shelved.asked, *sun, &mut shelved.used))
                    }
                    _ => None,
                });
        let (_, sun, used) = suns.max_by_key(|(asked, ..)| *asked)?;
        *used = self.frame;
        sun
    }

    pub(super) fn profile(
        &mut self,
        renderer: &mut Renderer,
        path: &str,
        wake: &Wake,
        failures: &mut Vec<String>,
    ) -> Option<LightProfileId> {
        let path = Asset::new(path);
        if let Some(known) = self.profiles.get(&path) {
            return *known;
        }
        let Loaded::Profile(profile) =
            self.fetch(renderer, Wanted::Profile(path.clone()), wake, failures)?
        else {
            return None;
        };
        let id = match renderer.three().create_light_profile(&profile) {
            Ok(id) => Some(id),
            Err(error) => {
                failures.push(format!("{path}: cannot upload: {error}"));
                None
            }
        };
        self.profiles.insert(path, id);
        id
    }

    fn fetch(
        &mut self,
        renderer: &Renderer,
        wanted: Wanted,
        wake: &Wake,
        failures: &mut Vec<String>,
    ) -> Option<Loaded> {
        let frame = self.frame;
        let mut shelf = self.shelf.lock();
        if let Some(shelved) = shelf.get_mut(&wanted) {
            shelved.used = frame;
            match &mut shelved.loading {
                Loading::Ready(loaded) => return Some(loaded.clone()),
                Loading::Pending => wake.wait(),
                Loading::Reported => {}
                failed @ Loading::Failed(_) => {
                    if let Loading::Failed(reason) = std::mem::replace(failed, Loading::Reported) {
                        failures.push(format!("{}: {reason}", wanted.path()));
                    }
                }
            }
            return None;
        }
        let shelved = Shelved {
            loading: Loading::Pending,
            asked: frame,
            used: frame,
        };
        shelf.insert(wanted.clone(), shelved);
        wake.wait();
        drop(shelf);
        let uploads = self
            .uploads
            .get_or_insert_with(|| renderer.uploads())
            .clone();
        let shelf = Arc::clone(&self.shelf);
        let rouse = wake.rouse();
        let key = wanted.clone();
        let spawned = std::thread::Builder::new()
            .name("rikka-animator-asset".into())
            .spawn(move || {
                let loaded = match load(&key, &uploads) {
                    Ok(loaded) => Loading::Ready(loaded),
                    Err(reason) => Loading::Failed(reason),
                };
                land(&shelf, &key, loaded, &uploads);
                rouse();
            });
        if let Err(error) = spawned {
            let failed = Loading::Failed(error.to_string());
            if let Some(uploads) = &self.uploads {
                land(&self.shelf, &wanted, failed, uploads);
            }
        }
        None
    }
}

fn land(shelf: &Shelf, wanted: &Wanted, loaded: Loading, uploads: &Uploads) {
    match shelf.lock().get_mut(wanted) {
        Some(shelved) => shelved.loading = loaded,
        None => {
            if let Loading::Ready(Loaded::Texture(id)) = loaded {
                uploads.destroy(id);
            }
        }
    }
}

impl Drop for Assets {
    fn drop(&mut self) {
        let Some(uploads) = &self.uploads else {
            return;
        };
        for (_, shelved) in self.shelf.lock().drain() {
            if let Loading::Ready(Loaded::Texture(id)) = shelved.loading {
                uploads.destroy(id);
            }
        }
    }
}

fn read(path: &Asset) -> Result<Vec<u8>, String> {
    rikka_fs::read_at_most(path.as_str(), MAX_ASSET_BYTES)
        .map_err(|error| format!("cannot read: {error}"))
}

fn decode(path: &Asset) -> Result<Image, String> {
    Image::from_bytes(&read(path)?).map_err(|error| format!("cannot decode: {error}"))
}

fn uploaded(made: rikka_renderer::Result<TextureId>) -> Result<Loaded, String> {
    made.map(Loaded::Texture)
        .map_err(|error| format!("cannot upload: {error}"))
}

fn load(wanted: &Wanted, uploads: &Uploads) -> Result<Loaded, String> {
    match wanted {
        Wanted::Texture { path, srgb } => {
            let image = decode(path)?;
            let (width, height) = image.dimensions();
            let format = match srgb {
                true => TextureFormat::Rgba8Srgb,
                false => TextureFormat::Rgba8Premultiplied,
            };
            uploaded(uploads.create(Pixels::new(width, height, format, image.into_rgba8())))
        }
        Wanted::Lookup(path) => {
            let text =
                String::from_utf8(read(path)?).map_err(|error| format!("cannot read: {error}"))?;
            let lookup =
                ColorLookup::parse(&text).map_err(|error| format!("cannot parse: {error}"))?;
            uploaded(uploads.create_color_lookup(&lookup))
        }
        Wanted::Panorama(path) => {
            let image = decode(path)?;
            let (width, height) = image.dimensions();
            let pixels = image.into_rgba32f();
            uploaded(uploads.create(Pixels::rgba32f(width, height, &pixels)))
        }
        Wanted::Sun { path, threshold } => {
            let image = decode(path)?;
            let (width, height) = image.dimensions();
            let pixels = image.into_rgba32f();
            let panorama = Panorama::new(width, height, &pixels)
                .map_err(|error| format!("cannot read the panorama: {error}"))?;
            Ok(Loaded::Sun(panorama.sun(f32::from_bits(*threshold))))
        }
        Wanted::Profile(path) => {
            let profile = IesProfile::parse(&read(path)?)
                .map_err(|error| format!("cannot parse: {error}"))?;
            Ok(Loaded::Profile(Arc::new(profile)))
        }
    }
}
