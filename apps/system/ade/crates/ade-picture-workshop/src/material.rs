use std::path::Path;

use ade_bench::make_room;
use ade_picture_tools::MaterialOrder;
use ade_shaders::kept;
use rikka_contact_sheet::{ContactSheet, Tile};
use rikka_image_edit::{Depth, Imaging, Picture, Recipe, Resampling, Resize};
use rikka_pixel_shader::{Map, PixelShader};
use rikka_tool::{Image, Reply};
use rikka_types::Color;

use crate::activity::Shown;
use crate::desk::Desk;
use crate::{Told, words};

const PREVIEW: u32 = 512;
const COLUMNS: u32 = 2;
const SEEN: [Map; 4] = [Map::Lit, Map::Color, Map::Normal, Map::Roughness];
const JOINED: [Map; 2] = [Map::Color, Map::Height];
const SEAM: f64 = 1.5;

fn drawn(imaging: &Imaging, shader: &PixelShader, map: Map, seed: u32, side: u32) -> Told<Picture> {
    imaging
        .blank(side, side, Depth::Eight, Color::TRANSPARENT)
        .and_then(|canvas| canvas.develop(&Recipe::new().then(shader.map(map).seed(seed))))
        .map_err(words)
}

/// Whether the picture goes on across its edges the way it goes on inside.
fn joins(picture: &Picture) -> Told<bool> {
    let bytes = picture.to_rgba8().map_err(words)?;
    let pixels = bytes.as_chunks::<4>().0;
    let side = picture.width() as usize;
    let off = |a: [u8; 4], b: [u8; 4]| -> u64 {
        let channels = a.into_iter().zip(b);
        channels.map(|(a, b)| u64::from(a.abs_diff(b))).sum()
    };
    let is_joined = |at: &dyn Fn(usize, usize) -> [u8; 4]| {
        let step = |line: usize| -> f64 {
            let along = (0..side).map(|other| off(at(line, other), at((line + 1) % side, other)));
            along.sum::<u64>() as f64 / side as f64
        };
        let most = (0..side - 1).map(step).fold(0.0, f64::max);
        step(side - 1) <= most + SEAM
    };
    Ok(is_joined(&|x, y| pixels[y * side + x]) && is_joined(&|y, x| pixels[y * side + x]))
}

fn tile(picture: &Picture, map: Map) -> Told<Tile> {
    let reduced = picture
        .develop(
            &Recipe::new()
                .then(Resize::new(PREVIEW, PREVIEW).resampling(Resampling::BicubicSmoother)),
        )
        .map_err(words)?;
    Ok(Tile {
        label: Some(map.name().to_owned()),
        rgba: reduced.to_rgba8().map_err(words)?,
        width: PREVIEW,
        height: PREVIEW,
    })
}

fn written(picture: &Picture, path: &Path) -> Told<()> {
    make_room(path)?;
    picture
        .save(path)
        .map_err(|error| format!("failed to write {}: {error}", path.display()))
}

impl Desk {
    pub(crate) fn material(&mut self, order: &MaterialOrder) -> Told<Reply> {
        let imaging = self.imaging()?;
        let shader = order.shader.compiled()?.shader;
        if !shader.is_surface() {
            return Err(
                "a material needs `Surface surface(Pixel p)`; `paint` is for `draw.shader`"
                    .to_owned(),
            );
        }
        let folder = match &order.folder {
            Some(folder) => folder.clone(),
            None => self.works.place(&order.name)?,
        };
        let draw = |map, side| drawn(&imaging, &shader, map, order.shader.seed, side);
        let mut whole: Vec<(Map, Picture)> = Vec::new();

        let mut lines = vec![format!(
            "Made \"{}\", {side}×{side}:",
            order.name,
            side = order.size
        )];
        let mut color = folder.clone();
        for map in &order.maps {
            let picture = draw(*map, order.size)?;
            let path = folder.join(format!("{}_{}.png", order.name, map.name()));
            written(&picture, &path)?;
            lines.push(format!("- {}: {}", map.name(), path.display()));
            if *map == Map::Color {
                color = path;
            }
            if SEEN.contains(map) {
                whole.push((*map, picture));
            }
        }

        let mut open = Vec::new();
        for map in JOINED {
            let picture = draw(map, PREVIEW)?;
            if !joins(&picture)? {
                open.push(map.name());
            }
        }
        lines.push(match open.is_empty() {
            true => "It tiles without a seam.".to_owned(),
            false => format!(
                "A seam shows in {}: use `p.uv * n` with a period of `int2(n)` in every noise.",
                open.join(" and ")
            ),
        });
        if let Some(code) = order.shader.written() {
            lines.push(kept(&self.works, &order.name, code));
        }

        let mut tiles = Vec::new();
        for map in SEEN {
            let known = whole.iter().position(|(known, _)| *known == map);
            let picture = match known {
                Some(at) => whole.swap_remove(at).1,
                None => draw(map, order.size)?,
            };
            if map == Map::Lit {
                self.show_material(Shown {
                    name: order.name.clone(),
                    picture: picture.clone(),
                    file: color.clone(),
                    is_written: true,
                    unwritten: None,
                    changed: None,
                });
            }
            tiles.push(tile(&picture, map)?);
        }
        let sheet = ContactSheet::new(tiles, COLUMNS).png().map_err(words)?;
        Ok(Reply::new(lines.join("\n")).image(Image::png(sheet)))
    }
}
