use std::sync::Arc;

use rikka_blend::BlendImporter;
use rikka_model_core::{Confidence, Error, Import, Importer, Warning};

use crate::support::{asset, registry};

#[test]
fn only_blender_files_are_claimed() {
    let scene = std::fs::read(asset("scene.blend")).expect("the asset exists");
    let old =
        std::fs::read(asset("TorusLightsCams_250_compressed.blend")).expect("the asset exists");
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut packed, b"solid not a blend file").expect("gzip");
    let packed = packed.finish().expect("gzip");
    let cases: [(&[u8], Confidence); 4] = [
        (b"BLENDER-v280RENDH", Confidence::Yes),
        (&scene, Confidence::Yes),
        (&old, Confidence::Yes),
        (&packed, Confidence::No),
    ];
    for (head, expected) in cases {
        assert_eq!(BlendImporter.sniff(&head[..head.len().min(4096)]), expected);
    }
}

fn unpacked_torus() -> Vec<u8> {
    let scene =
        std::fs::read(asset("TorusLightsCams_250_compressed.blend")).expect("the asset exists");
    let mut unpacked = Vec::new();
    std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&scene[..]), &mut unpacked)
        .expect("gzip");
    unpacked
}

#[test]
fn corrupt_files_fail() {
    let unpacked = unpacked_torus();
    let studio = std::fs::read(asset("studio.blend")).expect("the asset exists");
    let cases: [&[u8]; 3] = [
        b"BLENDER-v250REND",
        &unpacked[..unpacked.len() / 2],
        &studio[..studio.len() / 3],
    ];
    for bytes in cases {
        let result =
            Import::named_bytes("damaged.blend", Arc::<[u8]>::from(bytes), registry()).run();
        assert!(result.is_err(), "{} bytes were accepted", bytes.len());
    }
}

const FILE_HEADER: usize = 12;
const BLOCK_HEADER: usize = 24;
const FACE: usize = 20;
const TORUS_FACES: usize = 2304;

fn faces(bytes: &[u8]) -> std::ops::Range<usize> {
    let word =
        |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes")) as usize;
    let mut at = FILE_HEADER;
    loop {
        let (length, count) = (word(at + 4), word(at + 20));
        let start = at + BLOCK_HEADER;
        if &bytes[at..at + 4] == b"DATA" && count == TORUS_FACES && length == count * FACE {
            return start..start + length;
        }
        at = start + length;
    }
}

#[test]
fn faces_naming_missing_vertices_are_dropped() {
    let read = |bytes: Vec<u8>| {
        Import::named_bytes("torus.blend", bytes, registry())
            .run()
            .expect("the torus is read")
    };
    let intact = unpacked_torus();
    let mut damaged = intact.clone();
    let block = faces(&damaged);
    for face in damaged[block].as_chunks_mut::<FACE>().0.iter_mut().take(8) {
        face[..4].copy_from_slice(&0x7FFF_FFFF_u32.to_le_bytes());
    }

    let (intact, damaged) = (read(intact), read(damaged));
    assert!(damaged.triangle_count() < intact.triangle_count());
    assert!(
        damaged
            .warnings
            .iter()
            .any(|warning| matches!(warning, Warning::Repaired(_))),
        "{:?}",
        damaged.warnings
    );
}

struct Written(Vec<u8>);

impl Written {
    fn new() -> Self {
        Self(b"BLENDER-v300".to_vec())
    }

    fn block(&mut self, code: &[u8; 4], address: u64, layout: u32, body: &[u8]) {
        self.rows(code, address, layout, 1, body);
    }

    fn rows(&mut self, code: &[u8; 4], address: u64, layout: u32, count: u32, body: &[u8]) {
        self.0.extend_from_slice(code);
        self.0.extend_from_slice(&(body.len() as u32).to_le_bytes());
        self.0.extend_from_slice(&address.to_le_bytes());
        self.0.extend_from_slice(&layout.to_le_bytes());
        self.0.extend_from_slice(&count.to_le_bytes());
        self.0.extend_from_slice(body);
    }

    fn finish(self) -> Vec<u8> {
        self.finish_with(
            &["*parent", "type", "transflag"],
            &[("int", 4), ("Object", 16)],
            &[(1, &[(1, 0), (0, 1), (0, 2)])],
        )
    }

    fn finish_with(
        mut self,
        names: &[&str],
        types: &[(&str, u16)],
        structs: &[(u16, &[(u16, u16)])],
    ) -> Vec<u8> {
        let mut dna = b"SDNA".to_vec();
        let mut section = |tag: &[u8; 4], entries: &[&str]| {
            dna.resize(dna.len().next_multiple_of(4), 0);
            dna.extend_from_slice(tag);
            if !entries.is_empty() {
                dna.extend_from_slice(&(entries.len() as u32).to_le_bytes());
            }
            for entry in entries {
                dna.extend_from_slice(entry.as_bytes());
                dna.push(0);
            }
        };
        section(b"NAME", names);
        section(
            b"TYPE",
            &types.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
        );
        section(b"TLEN", &[]);
        dna.extend(types.iter().flat_map(|(_, size)| size.to_le_bytes()));
        dna.resize(dna.len().next_multiple_of(4), 0);
        dna.extend_from_slice(b"STRC");
        dna.extend_from_slice(&(structs.len() as u32).to_le_bytes());
        for &(kind, members) in structs {
            dna.extend_from_slice(&kind.to_le_bytes());
            dna.extend_from_slice(&(members.len() as u16).to_le_bytes());
            for (kind, name) in members {
                dna.extend_from_slice(&kind.to_le_bytes());
                dna.extend_from_slice(&name.to_le_bytes());
            }
        }
        self.block(b"DNA1", 1, 0, &dna);
        self.block(b"ENDB", 0, 0, &[]);
        self.0
    }
}

#[test]
fn members_without_elements_are_not_read() {
    let mut file = Written::new();
    let object = [0x2000_u64.to_le_bytes(), 1_u64.to_le_bytes()].concat();
    let mesh = [0x3000_u64.to_le_bytes(), 3_u64.to_le_bytes()].concat();
    file.block(b"OB\0\0", 0x1000, 0, &object);
    file.block(b"ME\0\0", 0x2000, 1, &mesh);
    file.block(b"DATA", 0x3000, 2, &[0; 36]);
    let file = file.finish_with(
        &[
            "*data",
            "type",
            "transflag",
            "*mvert",
            "totvert",
            "pad",
            "co[3]",
            "flag[0]",
        ],
        &[
            ("char", 1),
            ("int", 4),
            ("float", 4),
            ("Object", 16),
            ("Mesh", 16),
            ("MVert", 12),
        ],
        &[
            (3, &[(4, 0), (1, 1), (1, 2)]),
            (4, &[(5, 3), (1, 4), (1, 5)]),
            (5, &[(2, 6), (0, 7)]),
        ],
    );
    let model = Import::named_bytes("empty.blend", file, registry())
        .run()
        .expect("the points are read");
    assert_eq!(model.nodes.len(), 1);
}

#[test]
fn layers_sharing_one_block_are_refused() {
    const POINTS: usize = 1 << 20;
    const LAYERS: u32 = 2000;
    const FLOAT3: u32 = 48;
    let mut file = Written::new();
    let object = [0x2000_u64.to_le_bytes(), 1_u64.to_le_bytes()].concat();
    let mesh = [
        0x3000_u64.to_le_bytes(),
        u64::from(LAYERS).to_le_bytes(),
        (POINTS as u64).to_le_bytes(),
    ]
    .concat();
    let layers: Vec<u8> = (0..LAYERS)
        .flat_map(|layer| {
            let name = format!("l{layer:07}");
            [
                &u64::from(FLOAT3).to_le_bytes(),
                &0x4000_u64.to_le_bytes(),
                name.as_bytes(),
            ]
            .concat()
        })
        .collect();
    file.block(b"OB\0\0", 0x1000, 0, &object);
    file.block(b"ME\0\0", 0x2000, 1, &mesh);
    file.rows(b"DATA", 0x3000, 3, LAYERS, &layers);
    file.block(b"DATA", 0x4000, 0, &vec![0; POINTS * 12]);
    let file = file.finish_with(
        &[
            "*data", "type", "pad", "vdata", "totvert", "*layers", "totlayer", "name[8]",
        ],
        &[
            ("char", 1),
            ("int", 4),
            ("Object", 16),
            ("Mesh", 24),
            ("CustomData", 16),
            ("CustomDataLayer", 24),
        ],
        &[
            (2, &[(3, 0), (1, 1), (1, 2)]),
            (3, &[(4, 3), (1, 4), (1, 2)]),
            (4, &[(5, 5), (1, 6), (1, 2)]),
            (5, &[(1, 1), (1, 2), (0, 0), (0, 7)]),
        ],
    );
    let read = Import::named_bytes("layers.blend", file, registry()).run();
    assert!(matches!(read, Err(Error::Damaged(_))), "{read:?}");
}

#[test]
fn structures_with_endless_names_are_refused() {
    let name = "n".repeat(1 << 20);
    let structs: Vec<(u16, &[(u16, u16)])> = vec![(1, &[(0, 0)]); 1 << 16];
    let file = Written::new().finish_with(&[&name], &[("int", 4), (&name, 4)], &structs);
    let read = Import::named_bytes("names.blend", file, registry()).run();
    assert!(matches!(read, Err(Error::Damaged(_))), "{read:?}");
}

#[test]
fn objects_parented_in_a_ring_or_a_long_line_are_placed() {
    const OBJECTS: u64 = 100_000;
    let address = |object: u64| 0x1000 + object * 0x100;
    for ring in [true, false] {
        let mut file = Written::new();
        for object in 0..OBJECTS {
            let parent = match object + 1 < OBJECTS {
                true => address(object + 1),
                false if ring => address(0),
                false => 0,
            };
            let mut body = parent.to_le_bytes().to_vec();
            body.extend_from_slice(&[0; 8]);
            file.block(b"OB\0\0", address(object), 0, &body);
        }
        let model = Import::named_bytes("parents.blend", file.finish(), registry())
            .run()
            .expect("empties are read");
        assert_eq!(model.nodes.len() as u64, OBJECTS, "ring: {ring}");
    }
}
