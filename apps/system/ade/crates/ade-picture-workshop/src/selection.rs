use rikka_paint_document::{Region, Span};

pub(crate) fn told(region: &Region) -> String {
    let Some(area) = region.bounds() else {
        return "none".to_owned();
    };
    let spans = || region.rows().flat_map(|(_, spans)| spans.iter());
    let covered: f64 = spans()
        .map(|span| f64::from(span.end - span.start) * f64::from(span.coverage))
        .sum::<f64>()
        / f64::from(Span::FULL);
    let soft = spans().any(|span| span.coverage < Span::FULL);
    let shape = match (region.rectangular(), soft) {
        (Some(_), _) => ", a rectangle",
        (None, true) => ", soft edges",
        (None, false) => "",
    };
    format!(
        "x {}–{}, y {}–{} ({}×{}, {:.0} px{shape})",
        area.left,
        area.left + area.width,
        area.top,
        area.top + area.height,
        area.width,
        area.height,
        covered,
    )
}
