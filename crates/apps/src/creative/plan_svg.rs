//! Export at 100 px/m, converting the plan's upward Y axis to SVG's downward Y.
use creative::{FloorplanDoc, Vec2, plan_edit};
use creative::bridge::{VectorDoc, VectorPath, VectorText, TextAnchor};
use std::fmt::Write;

pub fn encode(plan: &FloorplanDoc) -> anyhow::Result<Vec<u8>> {
    let b = plan_edit::bounds(plan).ok_or_else(|| anyhow::anyhow!("{}", t!("Arquivo vazio.")))?;
    let mut svg = VectorDoc {
        width: b.width() * 100. + 100., height: b.height() * 100. + 100.,
        name: plan.title.clone(), ..Default::default()
    };
    let at = |p: Vec2| Vec2::new(50. + (p.x - b.min.x) * 100., 50. + (b.max.y - p.y) * 100.);
    let mut path = |points: &[Vec2], fill: &str, width: f32, closed: bool| {
        let mut d = String::new();
        for (i, point) in points.iter().enumerate() {
            let p = at(*point);
            let _ = write!(d, "{}{} {} ", if i == 0 { "M" } else { "L" }, p.x, p.y);
        }
        if closed { d.push('Z'); }
        svg.paths.push(VectorPath { d, fill: fill.into(), stroke: "#242424".into(), stroke_width: width, ..Default::default() });
    };
    let mut label = |item: plan_edit::PlanLabel| {
        let p = at(item.position);
        svg.texts.push(VectorText { x: p.x, y: p.y, text: item.text, anchor: TextAnchor::Middle, ..Default::default() });
    };
    for road in &plan.roads {
        let points = road.points.iter().map(|p| Vec2::new(p.x, p.y)).collect::<Vec<_>>();
        path(&points, "none", road.width_m * 100., false);
    }
    for room in &plan.rooms {
        let r = plan_edit::room_rect(room);
        path(&[r.min, Vec2::new(r.max.x, r.min.y), r.max, Vec2::new(r.min.x, r.max.y)], "none", 1., true);
        label(plan_edit::room_label(room));
    }
    for wall in &plan.walls {
        path(&plan_edit::wall_outline(wall), "#aaaaaa", 1., true);
    }
    for opening in &plan.openings {
        if let Some(wall) = plan_edit::find_wall(plan, &opening.wall_id) {
            path(&plan_edit::opening_outline(wall, opening), "white", 1., true);
            if let Some(swing) = plan_edit::door_swing(wall, opening, 32) {
                path(&swing.arc, "none", 1., false);
                path(&[swing.hinge, swing.open_end], "none", 2., false);
            }
        }
    }
    for fixture in &plan.fixtures {
        path(&plan_edit::fixture_outline(fixture), "none", 2., true);
    }
    for dimension in &plan.dimensions {
        let g = plan_edit::dimension_geometry(dimension);
        for line in [g.line, g.extension_a, g.extension_b] { path(&[line.a, line.b], "none", 1., false); }
        label(g.label);
    }
    Ok(svg.to_svg().into_bytes())
}

#[test]
fn labelled_room_opens_in_glifora() {
    let mut plan = FloorplanDoc::default();
    plan_edit::add_room(&mut plan, "Hall & lobby", Vec2::ZERO, 5., 4.).unwrap();
    let svg = String::from_utf8(encode(&plan).unwrap()).unwrap();
    let doc = creative::vector_edit::import_svg(&svg).unwrap();
    assert_eq!(doc.paths.len(), 1);
    assert!(doc.texts[0].text.contains("Hall & lobby"));
}
