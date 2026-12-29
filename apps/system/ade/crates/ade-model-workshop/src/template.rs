use std::path::Path;

use ade_model_edit::UV_LAYER;
use ade_model_view::Template;
use rikka_psd::{ChannelId, ColorMode, Compression, Depth, Document, Layer, Node, Plane, Rect};

use crate::{Told, words};

const PICTURE: &str = "Painting";

/// Writes a picture to paint on, with the edges of the UV map on a layer above it.
pub(crate) fn write(template: &Template, path: &Path) -> Told<()> {
    let (width, height) = (template.size.width, template.size.height);
    let mut document = Document::new(width, height, Depth::Eight, ColorMode::Rgb);
    document.layers = vec![
        layer(PICTURE, &template.picture, width, height)?,
        layer(UV_LAYER, &template.edges, width, height)?,
    ];
    let shown = planes(&template.picture, width, height)?;
    let shown: Vec<Plane> = shown.into_iter().map(|(_, plane)| plane).take(3).collect();
    document
        .set_composite(&shown, Compression::Rle)
        .map_err(words)?;
    let bytes = document.to_bytes().map_err(words)?;
    rikka_fs::replace(path, &bytes)
        .map_err(|error| format!("failed to write {}: {error}", path.display()))
}

fn layer(name: &str, rgba: &[u8], width: u32, height: u32) -> Told<Node> {
    let mut layer = Layer::new(name);
    let bounds = Rect::from_size(0, 0, width, height);
    layer
        .set_pixels(bounds, &planes(rgba, width, height)?, Compression::Rle)
        .map_err(words)?;
    Ok(Node::Layer(layer))
}

fn planes(rgba: &[u8], width: u32, height: u32) -> Told<Vec<(ChannelId, Plane)>> {
    let channels = [
        ChannelId::Color(0),
        ChannelId::Color(1),
        ChannelId::Color(2),
        ChannelId::Transparency,
    ];
    channels
        .into_iter()
        .enumerate()
        .map(|(at, channel)| {
            let samples: Vec<u8> = rgba.iter().skip(at).step_by(4).copied().collect();
            let plane = Plane::from_bytes(width, height, Depth::Eight, &samples).map_err(words)?;
            Ok((channel, plane))
        })
        .collect()
}
