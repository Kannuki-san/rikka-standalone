use std::cell::RefCell;

use rikka_image_edit::{Depth, Imaging, Picture, Program, Recipe};
use rikka_pixel_shader::{Error, Map, compile};
use rikka_types::Color;

thread_local! {
    static IMAGING: RefCell<Option<Imaging>> = const { RefCell::new(None) };
}

fn imaging() -> Imaging {
    IMAGING.with_borrow_mut(|held| {
        held.get_or_insert_with(|| Imaging::headless().expect("a GPU"))
            .clone()
    })
}

fn blank(side: u32) -> Picture {
    imaging()
        .blank(side, side, Depth::Eight, Color::TRANSPARENT)
        .expect("a picture")
}

fn drawn(picture: &Picture, program: Program) -> Vec<[u8; 4]> {
    let drawn = picture
        .develop(&Recipe::new().then(program))
        .expect("the program runs");
    let bytes = drawn.to_rgba8().expect("its pixels");
    bytes.as_chunks::<4>().0.to_vec()
}

#[test]
fn a_program_paints_with_its_parameters() {
    let knobs = [("red".to_owned(), 1.0), ("half".to_owned(), 8.0)];
    let mut shader = compile(
        "float4 paint(Pixel p) { return float4(p.at.x < k.half ? k.red : 0.0, 0.0, 1.0, 1.0); }",
        &knobs,
    )
    .expect("it compiles");
    let pixels = drawn(&blank(16), shader.program());
    assert_eq!(pixels[0], [255, 0, 255, 255]);
    assert_eq!(pixels[15], [0, 0, 255, 255]);

    shader.set("red", 0.0).expect("a known parameter");
    assert_eq!(drawn(&blank(16), shader.program())[0], [0, 0, 255, 255]);
    assert!(matches!(
        shader.set("blue", 1.0),
        Err(Error::UnknownKnob { .. })
    ));
}

#[test]
fn a_shape_gets_volume_from_its_edge() {
    let disc = compile(
        "float4 paint(Pixel p) { return float4(1.0, 1.0, 1.0, inside(circle(p.at, p.size / 2.0, 24.0))); }",
        &[],
    )
    .expect("it compiles");
    let shape = blank(64)
        .develop(&Recipe::new().then(disc.program()))
        .expect("a disc");
    let shaded = compile(
        "float4 paint(Pixel p) {
            float light = lit(p.at, 20.0, float3(-1.0, -1.0, 1.0));
            return float4(float3(light), p.layer.a);
        }",
        &[],
    )
    .expect("it compiles");
    let pixels = drawn(&shape, shaded.program());
    let light = |x: usize, y: usize| pixels[y * 64 + x][0];
    assert!(light(20, 20) > light(32, 32), "the lit side is brighter");
    assert!(light(32, 32) > light(44, 44), "the far side is darker");
}

#[test]
fn a_material_tiles_and_gives_all_its_maps() {
    let material = compile(
        "Surface surface(Pixel p) {
            Surface s = {};
            float3 cell = cells(p.uv * 6.0, int2(6), 3u);
            float bump = smoothstep(0.02, 0.12, cell.y);
            s.color = lerp(rgb(0x404040u), hsv(0.08, 0.4, 0.4 + 0.4 * cell.z), bump);
            s.height = bump * 6.0 + fbm(p.uv * 16.0, int2(16), 4, 9u);
            s.roughness = lerp(0.95, 0.5, bump);
            return s;
        }",
        &[],
    )
    .expect("it compiles");
    assert!(material.is_surface());
    let side = 128;
    let canvas = blank(side as u32);
    for map in Map::ALL {
        let pixels = drawn(&canvas, material.map(map));
        let off = |a: [u8; 4], b: [u8; 4]| -> f64 {
            (0..3).map(|at| f64::from(a[at].abs_diff(b[at]))).sum()
        };
        let mean = |x: usize| -> f64 {
            let pairs =
                (0..side).map(|y| off(pixels[y * side + x], pixels[y * side + (x + 1) % side]));
            pairs.sum::<f64>() / side as f64
        };
        let within = (0..side - 1).map(mean).fold(0.0, f64::max);
        assert!(
            mean(side - 1) <= within + 1.0,
            "{} has a seam: {} against {within}",
            map.name(),
            mean(side - 1)
        );
    }
    let flat = compile(
        "Surface surface(Pixel p) { Surface s = {}; return s; }",
        &[],
    )
    .expect("flat");
    assert_eq!(
        drawn(&canvas, flat.map(Map::Normal))[0],
        [128, 128, 255, 255]
    );
}

#[test]
fn programs_that_might_not_end_or_reach_out_are_refused() {
    assert!(matches!(
        compile("Surface surface(Pixel p) { Surface s; return s; }", &[]),
        Err(Error::Unset { .. })
    ));
    let body = |inner: &str| format!("float4 paint(Pixel p) {{ {inner} return p.layer; }}");
    let refused = |inner: &str| compile(&body(inner), &[]).expect_err(inner);
    assert!(matches!(
        refused("while (true) {}"),
        Error::Forbidden { .. }
    ));
    assert!(matches!(refused("for (;;) {}"), Error::Unbounded { .. }));
    assert!(matches!(
        refused("for (int i = 0; i < 9; i++) { i = 0; }"),
        Error::Unbounded { .. }
    ));
    assert!(matches!(
        refused("for (int i = 0; i < 9; i++) { i -= 1; }"),
        Error::Unbounded { .. }
    ));
    assert!(matches!(
        refused(
            "float s = 0.0; for (int i = 0; i < 400; i++) for (int j = 0; j < 400; j++) s += 1.0;"
        ),
        Error::Endless { .. }
    ));
    for reach in [
        "Ptr<float> x;",
        "RWTexture2D<float> x;",
        "float y = pc.time;",
        "plane_writes[0];",
    ] {
        assert!(matches!(refused(reach), Error::Forbidden { .. }), "{reach}");
    }
    assert!(matches!(compile("float x;", &[]), Err(Error::NoFunction)));
}

#[test]
fn loops_count_through_the_functions_they_call() {
    let program = |helpers: &str, inner: &str| {
        compile(
            &format!("{helpers} float4 paint(Pixel p) {{ {inner} return p.layer; }}"),
            &[],
        )
    };
    let far = "float far(float2 at) { float s = 0.0; for (int i = 0; i < 200; i++) { s += at.x; } return s; }";
    program(far, "float a = far(p.at) + far(p.uv);").expect("two calls are fine");
    let often = "float a = 0.0; for (int i = 0; i < 200; i++) { a += far(p.at); }";
    assert!(matches!(
        program(far, often),
        Err(Error::Endless { turns: 40_000, .. })
    ));

    let doubling: String = (1..40)
        .map(|at| {
            format!(
                "float f{at}(float x) {{ return f{0}(x) + f{0}(x); }} ",
                at - 1
            )
        })
        .collect();
    let doubling = format!("float f0(float x) {{ return x; }} {doubling}");
    assert!(matches!(
        program(&doubling, "float a = f39(1.0);"),
        Err(Error::Endless { .. })
    ));

    let circle =
        "float a(float x); float b(float x) { return a(x); } float a(float x) { return b(x); }";
    assert!(matches!(
        program(circle, "float c = a(1.0);"),
        Err(Error::Recursive { .. })
    ));
    let same = "float n(float3 x) { return x.x; } float n(float2 x) { return n(float3(x, 0.0)); }";
    program(same, "float c = n(p.at);").expect("one overload calls another");
    let itself = "float n(float x) { return n(x); }";
    assert!(matches!(
        program(itself, "float c = n(1.0);"),
        Err(Error::Recursive { .. })
    ));
    let whole = format!("for (int i = 0; i <= {}; i++) {{}}", u64::MAX);
    assert!(matches!(program("", &whole), Err(Error::Endless { .. })));
}

#[test]
fn a_mistake_is_told_with_its_line() {
    let wrong = "float4 paint(Pixel p) {\n    float a = 1.0;\n    return missing(a);\n}";
    let Err(Error::Rejected(told)) = compile(wrong, &[]) else {
        panic!("it is refused by the compiler");
    };
    assert!(told.contains("missing"), "{told}");
    assert!(told.contains('3'), "{told}");
}

#[test]
fn light_moves_evenly_over_a_shape() {
    let bar = compile(
        "float4 paint(Pixel p) { return float4(1.0, 1.0, 1.0, inside(box(p.at, p.size / 2.0, float2(50.0, 24.0), 4.0))); }",
        &[],
    )
    .expect("it compiles");
    let shape = blank(128)
        .develop(&Recipe::new().then(bar.program()))
        .expect("a bar");
    let shaded = compile(
        "float4 paint(Pixel p) { return float4(relief(p.at, 40.0) * 0.5 + 0.5, p.layer.a); }",
        &[],
    )
    .expect("it compiles");
    let pixels = drawn(&shape, shaded.program());
    let at = |x: usize, y: usize| pixels[y * 128 + x];
    for y in 48..80 {
        for x in 30..97 {
            let step = at(x, y)[1].abs_diff(at(x + 1, y)[1]);
            assert!(step <= 12, "a crease at ({x}, {y}): {step}");
        }
    }
}
