use ade_shaders::ShaderOrder;
use rikka_assist_steps::{Fields, Parsed};
use rikka_pixel_shader::Map;
use serde_json::Value as Json;

use super::file::{folder, stem};
use crate::order::{MaterialOrder, Order, Request};

const SIDES: std::ops::RangeInclusive<u32> = 64..=4096;
const SIDE: u32 = 1024;
const USUAL: [Map; 4] = [Map::Color, Map::Normal, Map::Packed, Map::Height];

fn map(value: &Json) -> Parsed<Map> {
    let known = || Map::ALL.map(Map::name).join(", ");
    let name = value.as_str().unwrap_or_default();
    Map::ALL
        .into_iter()
        .find(|map| map.name() == name)
        .ok_or_else(|| format!("`maps`: there is no map {value}; there are {}", known()))
}

pub(crate) fn material(input: Json) -> Parsed<Order> {
    let known = [
        "name", "code", "file", "params", "seed", "size", "maps", "folder",
    ];
    let mut fields = Fields::of(input, &known, "Material")?;
    let mut maps = fields
        .array("maps")?
        .map(|maps| maps.iter().map(map).collect::<Parsed<Vec<Map>>>())
        .transpose()?
        .unwrap_or_else(|| USUAL.to_vec());
    if maps.is_empty() {
        return Err("`maps` is empty".to_owned());
    }
    maps.dedup();
    let order = MaterialOrder {
        name: stem(&fields.needed_text("name")?)?,
        shader: ShaderOrder::read(&mut fields)?,
        size: fields.count_in("size", SIDES)?.unwrap_or(SIDE),
        maps,
        folder: fields
            .path("folder")?
            .map(|path| folder(&path, rikka_dirs::home()))
            .transpose()?,
    };
    fields.finish()?;
    Ok(Order {
        document: None,
        request: Request::Material(order),
    })
}
