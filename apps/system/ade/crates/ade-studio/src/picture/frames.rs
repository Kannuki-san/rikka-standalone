use ade_picture_workshop::Shown;
use rikka_image_edit::{Picture, Recipe, Resampling, Resize};
use rikka_types::Size;
use rikka_ui::ComputedImage;

const OVERVIEW: u32 = 2048;

/// One state of a picture, ready to be drawn: whole, and reduced where whole is far too fine.
#[derive(Clone, Debug)]
pub(crate) struct Frames {
    pub(crate) size: Size,
    whole: ComputedImage,
    overview: Option<(f32, ComputedImage)>,
}

fn drawn(picture: &Picture) -> rikka_image_edit::Result<ComputedImage> {
    let image = ComputedImage::new();
    image.show(picture.shown()?);
    Ok(image)
}

impl Frames {
    pub(crate) fn of(shown: &Shown) -> rikka_image_edit::Result<Frames> {
        let picture = &shown.picture;
        let (width, height) = picture.dimensions();
        let longest = width.max(height);
        let overview = match longest > OVERVIEW {
            true => {
                let share = OVERVIEW as f32 / longest as f32;
                let side = |length: u32| ((length as f32 * share).round() as u32).max(1);
                let reduced = picture.develop(&Recipe::new().then(
                    Resize::new(side(width), side(height)).resampling(Resampling::BicubicSmoother),
                ))?;
                Some((share, drawn(&reduced)?))
            }
            false => None,
        };
        Ok(Frames {
            size: Size::new(width as f32, height as f32),
            whole: drawn(picture)?,
            overview,
        })
    }

    /// The image whose pixels come closest to the screen's at `scale`.
    pub(crate) fn at(&self, scale: f32) -> &ComputedImage {
        match &self.overview {
            Some((share, overview)) if scale <= *share => overview,
            _ => &self.whole,
        }
    }
}
