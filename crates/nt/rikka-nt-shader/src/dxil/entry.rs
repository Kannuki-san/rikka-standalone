use super::meshes::MeshState;
use super::module::{Constant, Definition, Metadata, Module, ValueId};
use crate::emit::RangeKind;
use crate::emit::interface::SHADING_RATE;
use crate::{Component, Element, Error, Interface, Result, Stage};

pub(super) mod semantic {
    pub(crate) const VERTEX: u32 = 1;
    pub(crate) const INSTANCE: u32 = 2;
    pub(crate) const POSITION: u32 = 3;
    pub(crate) const LAYER: u32 = 4;
    pub(crate) const VIEWPORT: u32 = 5;
    pub(crate) const CLIP_DISTANCE: u32 = 6;
    pub(crate) const CULL_DISTANCE: u32 = 7;
    pub(crate) const PRIMITIVE: u32 = 10;
    pub(crate) const SAMPLE: u32 = 12;
    pub(crate) const FRONT_FACE: u32 = 13;
    pub(crate) const COVERAGE: u32 = 14;
    pub(crate) const DEPTH: u32 = 17;
    pub(crate) const DEPTH_LESS_EQUAL: u32 = 18;
    pub(crate) const DEPTH_GREATER_EQUAL: u32 = 19;
    pub(crate) const STENCIL: u32 = 20;
    pub(crate) const FACTOR: u32 = 25;
    pub(crate) const INSIDE_FACTOR: u32 = 26;
    pub(crate) const BARYCENTRICS: u32 = 28;
    pub(crate) const SHADING_RATE: u32 = 29;
    pub(crate) const CULL_PRIMITIVE: u32 = 30;
}

#[derive(Clone, Debug)]
pub(super) struct Signature {
    pub(super) id: u32,
    pub(super) name: String,
    pub(super) index: u32,
    pub(super) component: u32,
    pub(super) semantic: u32,
    pub(super) interpolation: u32,
    pub(super) rows: u32,
    pub(super) columns: u32,
    pub(super) place: Option<(u32, u32)>,
}

pub(super) mod shape {
    pub(crate) const TEXTURE_1D: u32 = 1;
    pub(crate) const TEXTURE_2D: u32 = 2;
    pub(crate) const TEXTURE_2D_SAMPLES: u32 = 3;
    pub(crate) const TEXTURE_3D: u32 = 4;
    pub(crate) const CUBE: u32 = 5;
    pub(crate) const ARRAY_1D: u32 = 6;
    pub(crate) const ARRAY_2D: u32 = 7;
    pub(crate) const ARRAY_2D_SAMPLES: u32 = 8;
    pub(crate) const CUBE_ARRAY: u32 = 9;
    pub(crate) const TYPED_BUFFER: u32 = 10;
    pub(crate) const RAW_BUFFER: u32 = 11;
    pub(crate) const STRUCTURED_BUFFER: u32 = 12;
    pub(crate) const CONSTANTS_AS_TEXELS: u32 = 15;
    pub(crate) const FEEDBACK_2D: u32 = 17;
    pub(crate) const FEEDBACK_ARRAY_2D: u32 = 18;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Contents {
    pub(super) shape: u32,
    pub(super) component: u32,
    pub(super) stride: u32,
    pub(super) is_coherent: bool,
    pub(super) is_ordered: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Declared {
    pub(super) global: Option<u32>,
    pub(super) kind: RangeKind,
    pub(super) id: u32,
    pub(super) space: u32,
    pub(super) first: u32,
    pub(super) contents: Contents,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct GeometryState {
    pub(super) primitive: u32,
    pub(super) most_vertices: u32,
    pub(super) topology: u32,
    pub(super) instances: u32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct HullState {
    pub(super) patch_function: ValueId,
    pub(super) input_points: u32,
    pub(super) output_points: u32,
    pub(super) domain: u32,
    pub(super) partitioning: u32,
    pub(super) primitive: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Flags(u64);

impl Flags {
    pub(super) fn forces_early_tests(self) -> bool {
        self.0 & 1 << 3 != 0
    }

    pub(super) fn has_short_numbers(self) -> bool {
        self.0 & 1 << 23 != 0
    }
}

#[derive(Debug)]
pub(super) struct Entry {
    pub(super) stage: Stage,
    pub(super) function: Option<u32>,
    pub(super) inputs: Vec<Signature>,
    pub(super) outputs: Vec<Signature>,
    pub(super) patch: Vec<Signature>,
    pub(super) declared: Vec<Declared>,
    pub(super) flags: Flags,
    pub(super) thread_counts: [u32; 3],
    pub(super) geometry: Option<GeometryState>,
    pub(super) hull: Option<HullState>,
    pub(super) mesh: Option<MeshState>,
    pub(super) domain: Option<(u32, u32)>,
    pub(super) wave_sizes: Option<(u32, u32)>,
}

mod tag {
    pub(super) const FLAGS: u32 = 0;
    pub(super) const STAGE: u32 = 8;
}

#[derive(Clone, Copy)]
struct Reader<'a>(&'a Module);

fn missing() -> Error {
    Error::Damaged("metadata")
}

impl<'a> Reader<'a> {
    fn node(self, id: u32) -> Result<&'a [Option<u32>]> {
        match self.0.metadata.get(id as usize) {
            Some(Metadata::Node(parts)) => Ok(parts),
            _ => Err(missing()),
        }
    }

    fn part(self, node: &[Option<u32>], index: usize) -> Option<&'a Metadata> {
        self.0.metadata.get((*node.get(index)?)? as usize)
    }

    fn child(self, node: &[Option<u32>], index: usize) -> Option<&'a [Option<u32>]> {
        match self.part(node, index)? {
            Metadata::Node(parts) => Some(parts),
            _ => None,
        }
    }

    fn value(self, node: &[Option<u32>], index: usize) -> Option<&'a Definition> {
        match self.part(node, index)? {
            Metadata::Value(id) => Some(&self.0.values.get(*id as usize)?.definition),
            _ => None,
        }
    }

    fn number(self, node: &[Option<u32>], index: usize) -> Option<u64> {
        match self.value(node, index)? {
            Definition::Constant(Constant::Integer(value)) => Some(*value),
            Definition::Constant(Constant::Null) => Some(0),
            _ => None,
        }
    }

    fn word(self, node: &[Option<u32>], index: usize) -> Result<u32> {
        self.number(node, index)
            .map(|number| number as u32)
            .ok_or_else(missing)
    }

    fn tagged(self, node: &'a [Option<u32>]) -> impl Iterator<Item = (u32, usize)> + 'a {
        (0..node.len() / 2)
            .filter_map(move |pair| Some((self.number(node, pair * 2)? as u32, pair * 2 + 1)))
    }

    fn signature(self, node: Option<&'a [Option<u32>]>) -> Result<Vec<Signature>> {
        let mut elements = Vec::new();
        for element in node.unwrap_or_default().iter().flatten() {
            let element = self.node(*element)?;
            let row = self.number(element, 8).unwrap_or_default() as i32;
            let column = self.number(element, 9).unwrap_or_default() as i8;
            let name = match self.part(element, 1) {
                Some(Metadata::Text(name)) => name.clone(),
                _ => String::new(),
            };
            let indices = self.child(element, 4).unwrap_or_default();
            elements.push(Signature {
                id: self.word(element, 0)?,
                name,
                index: self.number(indices, 0).unwrap_or_default() as u32,
                component: self.word(element, 2)?,
                semantic: self.word(element, 3)?,
                interpolation: self.word(element, 5)?,
                rows: self.word(element, 6)?,
                columns: self.word(element, 7)?,
                place: (row >= 0 && column >= 0).then_some((row as u32, column as u32)),
            });
        }
        Ok(elements)
    }

    fn resources(self, node: Option<&'a [Option<u32>]>) -> Result<Vec<Declared>> {
        const ELEMENT: u32 = 0;
        const STRIDE: u32 = 1;
        const FEEDBACK: u32 = 2;
        const KINDS: [RangeKind; 4] = [
            RangeKind::Read,
            RangeKind::Change,
            RangeKind::Constants,
            RangeKind::Sampler,
        ];
        let mut declared = Vec::new();
        let Some(node) = node else {
            return Ok(declared);
        };
        for (index, kind) in KINDS.into_iter().enumerate() {
            for range in self.child(node, index).unwrap_or_default().iter().flatten() {
                let range = self.node(*range)?;
                let mut contents = Contents {
                    shape: 0,
                    component: 0,
                    stride: 0,
                    is_coherent: false,
                    is_ordered: false,
                };
                let tags_at = match kind {
                    RangeKind::Read => 8,
                    RangeKind::Change => {
                        contents.is_coherent = self.number(range, 7).unwrap_or_default() != 0;
                        contents.is_ordered = self.number(range, 9).unwrap_or_default() != 0;
                        10
                    }
                    _ => usize::MAX,
                };
                if tags_at != usize::MAX {
                    contents.shape = self.word(range, 6)?;
                    if let Some(tags) = self.child(range, tags_at) {
                        for (tag, at) in self.tagged(tags) {
                            let value = self.number(tags, at).unwrap_or_default() as u32;
                            match tag {
                                ELEMENT | FEEDBACK => contents.component = value,
                                STRIDE => contents.stride = value,
                                _ => {}
                            }
                        }
                    }
                }
                let mut named = self.value(range, 1);
                while let Some(Definition::Constant(Constant::Cast(from))) = named {
                    let from = self.0.values.get(*from as usize);
                    named = from.map(|value| &value.definition);
                }
                let global = match named {
                    Some(Definition::Global(global)) => Some(*global),
                    _ => None,
                };
                declared.push(Declared {
                    global,
                    kind,
                    id: self.word(range, 0)?,
                    space: self.word(range, 3)?,
                    first: self.word(range, 4)?,
                    contents,
                });
            }
        }
        Ok(declared)
    }
}

pub(super) fn stage_from(number: u32) -> Result<Stage> {
    Stage::from_number(number)
}

impl Entry {
    pub(super) fn read(module: &Module, stage: Stage) -> Result<Self> {
        let reader = Reader(module);
        let entry = module
            .named
            .get("dx.entryPoints")
            .and_then(|nodes| nodes.first())
            .ok_or_else(missing)?;
        Self::from_node(reader, reader.node(*entry)?, stage)
    }

    pub(super) fn read_all(module: &Module) -> Result<Vec<(String, Self)>> {
        let reader = Reader(module);
        let mut nodes = module.named.get("dx.entryPoints").into_iter().flatten();
        let common = reader.node(*nodes.next().ok_or_else(missing)?)?;
        let declared = reader.resources(reader.child(common, 3))?;
        let mut flags = Flags::default();
        let properties = reader.child(common, 4).unwrap_or_default();
        for (tag, at) in reader.tagged(properties) {
            if tag == tag::FLAGS {
                flags = Flags(reader.number(properties, at).unwrap_or_default());
            }
        }
        let mut all = Vec::new();
        for node in nodes {
            let node = reader.node(*node)?;
            let properties = reader.child(node, 4).unwrap_or_default();
            let stage = reader
                .tagged(properties)
                .find(|(tag, _)| *tag == tag::STAGE)
                .and_then(|(_, at)| reader.number(properties, at));
            let Some(Metadata::Text(name)) = reader.part(node, 1) else {
                continue;
            };
            let Some(Ok(stage)) = stage.map(|stage| stage_from(stage as u32)) else {
                continue;
            };
            let mut entry = Self::from_node(reader, node, stage)?;
            entry.declared.clone_from(&declared);
            entry.flags = flags;
            all.push((name.trim_start_matches('\u{1}').to_owned(), entry));
        }
        Ok(all)
    }

    fn from_node(reader: Reader<'_>, entry: &[Option<u32>], stage: Stage) -> Result<Self> {
        let function = match reader.value(entry, 0) {
            Some(Definition::Function(function)) => Some(*function),
            None if stage == Stage::Hull => None,
            _ => return Err(missing()),
        };
        let signatures = reader.child(entry, 2).unwrap_or_default();
        let mut found = Self {
            stage,
            function,
            inputs: reader.signature(reader.child(signatures, 0))?,
            outputs: reader.signature(reader.child(signatures, 1))?,
            patch: reader.signature(reader.child(signatures, 2))?,
            declared: reader.resources(reader.child(entry, 3))?,
            flags: Flags::default(),
            thread_counts: [1; 3],
            geometry: None,
            hull: None,
            mesh: None,
            domain: None,
            wave_sizes: None,
        };
        let properties = reader.child(entry, 4).unwrap_or_default();
        for (tag, at) in reader.tagged(properties) {
            found.property(reader, properties, tag, at)?;
        }
        Ok(found)
    }

    fn property(
        &mut self,
        reader: Reader,
        properties: &[Option<u32>],
        tag: u32,
        at: usize,
    ) -> Result<()> {
        const GEOMETRY: u32 = 1;
        const DOMAIN: u32 = 2;
        const HULL: u32 = 3;
        const THREADS: u32 = 4;
        const MESH: u32 = 9;
        const AMPLIFICATION: u32 = 10;
        const WAVE_SIZE: u32 = 11;
        const WAVE_RANGE: u32 = 23;
        if tag == tag::FLAGS {
            self.flags = Flags(reader.number(properties, at).unwrap_or_default());
            return Ok(());
        }
        let Some(node) = reader.child(properties, at) else {
            return Ok(());
        };
        let word = |index| reader.word(node, index);
        match tag {
            GEOMETRY => {
                self.geometry = Some(GeometryState {
                    primitive: word(0)?,
                    most_vertices: word(1)?,
                    topology: word(3)?,
                    instances: word(4)?,
                });
            }
            DOMAIN => self.domain = Some((word(0)?, word(1)?)),
            HULL => {
                let Some(Metadata::Value(patch_function)) = reader.part(node, 0) else {
                    return Err(missing());
                };
                self.hull = Some(HullState {
                    patch_function: *patch_function,
                    input_points: word(1)?,
                    output_points: word(2)?,
                    domain: word(3)?,
                    partitioning: word(4)?,
                    primitive: word(5)?,
                });
            }
            THREADS => self.thread_counts = [word(0)?, word(1)?, word(2)?],
            MESH | AMPLIFICATION => {
                let threads = reader.child(node, 0).ok_or_else(missing)?;
                let count = |index| reader.word(threads, index);
                self.thread_counts = [count(0)?, count(1)?, count(2)?];
                if tag == MESH {
                    self.mesh = Some(MeshState {
                        most_vertices: word(1)?,
                        most_primitives: word(2)?,
                        topology: word(3)?,
                    });
                }
            }
            WAVE_SIZE => self.wave_sizes = Some((word(0)?, word(0)?)),
            WAVE_RANGE => self.wave_sizes = Some((word(0)?, word(1)?)),
            _ => {}
        }
        Ok(())
    }

    pub(super) fn interface(&self) -> Interface {
        let domain = self
            .hull
            .map(|hull| hull.domain)
            .or(self.domain.map(|(domain, _)| domain));
        let all = |signature: &[Signature]| {
            signature
                .iter()
                .flat_map(|element| element.elements(domain))
                .collect()
        };
        Interface {
            inputs: all(&self.inputs),
            outputs: all(&self.outputs),
            patch: all(&self.patch),
        }
    }
}

impl Signature {
    pub(super) fn component(&self) -> Component {
        const SIGNED: [u32; 3] = [2, 4, 6];
        const UNSIGNED: [u32; 4] = [1, 3, 5, 7];
        if SIGNED.contains(&self.component) {
            Component::Signed
        } else if UNSIGNED.contains(&self.component) {
            Component::Unsigned
        } else {
            Component::Float
        }
    }

    fn elements(&self, domain: Option<u32>) -> Vec<Element> {
        const LINES: u32 = 1;
        const TRIANGLES: u32 = 2;
        let Some((row, column)) = self.place else {
            return Vec::new();
        };
        (0..self.rows)
            .map(|index| Element {
                system_value: match self.semantic {
                    semantic::POSITION => 1,
                    semantic::CLIP_DISTANCE => 2,
                    semantic::CULL_DISTANCE => 3,
                    semantic::LAYER => 4,
                    semantic::VIEWPORT => 5,
                    semantic::VERTEX => 6,
                    semantic::PRIMITIVE => 7,
                    semantic::INSTANCE => 8,
                    semantic::FRONT_FACE => 9,
                    semantic::SAMPLE => 10,
                    semantic::SHADING_RATE => SHADING_RATE,
                    semantic::FACTOR => match domain {
                        Some(LINES) => 22 - index,
                        Some(TRIANGLES) => 17 + index,
                        _ => 11 + index,
                    },
                    semantic::INSIDE_FACTOR if domain == Some(TRIANGLES) => 20,
                    semantic::INSIDE_FACTOR => 15 + index,
                    _ => 0,
                },
                register: row + index,
                mask: (((1u32 << self.columns) - 1) << column) as u8,
                component: self.component(),
            })
            .collect()
    }
}
