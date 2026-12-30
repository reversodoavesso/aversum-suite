//! Pure-Rust Mermaid diagram parser and SVG renderer.
//!
//! Supports `flowchart`/`graph`, `sequenceDiagram`, `stateDiagram` (`-v2`), `classDiagram`,
//! `erDiagram`, `pie`, `gantt`, `gitGraph`, and `mindmap`. Zero JavaScript or WebView overhead.

use std::collections::HashMap;

use crate::model::xml_escape;

/// Visual theme used when emitting Mermaid SVGs (matches `kit::Palette` light/dark modes).
#[derive(Clone, Debug)]
pub struct MermaidTheme {
    pub bg: &'static str,
    pub surface: &'static str,
    pub surface_alt: &'static str,
    pub border: &'static str,
    pub text: &'static str,
    pub muted: &'static str,
    pub accent: &'static str,
    pub series: [&'static str; 6],
}

impl MermaidTheme {
    pub fn dark() -> Self {
        Self {
            bg: "#18191D",
            surface: "#23252B",
            surface_alt: "#2C2F37",
            border: "#4B505E",
            text: "#ECEFF4",
            muted: "#9AA2B1",
            accent: "#60A5FA",
            series: ["#60A5FA", "#34D399", "#FBBF24", "#F472B6", "#A78BFA", "#FB7185"],
        }
    }

    pub fn light() -> Self {
        Self {
            bg: "#FFFFFF",
            surface: "#F4F6FA",
            surface_alt: "#E9EDF5",
            border: "#9CA3AF",
            text: "#18191D",
            muted: "#5B6472",
            accent: "#2563EB",
            series: ["#2563EB", "#059669", "#D97706", "#DB2777", "#7C3AED", "#E11D48"],
        }
    }

    pub fn for_mode(dark: bool) -> Self {
        if dark { Self::dark() } else { Self::light() }
    }
}

/// Renders a Mermaid diagram source string to a standalone SVG document.
pub fn render_svg(source: &str, theme: &MermaidTheme) -> Result<String, String> {
    let lines: Vec<&str> = source
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("%%"))
        .collect();
    let Some(first) = lines.first().copied() else {
        return Err("Empty Mermaid diagram.".into());
    };
    let lower = first.to_ascii_lowercase();
    if lower.starts_with("flowchart") || lower.starts_with("graph") {
        render_flowchart(&lines, theme)
    } else if lower.starts_with("sequencediagram") {
        render_sequence(&lines[1..], theme)
    } else if lower.starts_with("statediagram") {
        render_state(&lines[1..], theme)
    } else if lower.starts_with("classdiagram") {
        render_class(&lines[1..], theme)
    } else if lower.starts_with("erdiagram") {
        render_er(&lines[1..], theme)
    } else if lower.starts_with("pie") {
        render_pie(&lines, theme)
    } else if lower.starts_with("gantt") {
        render_gantt(&lines[1..], theme)
    } else if lower.starts_with("gitgraph") {
        render_gitgraph(&lines[1..], theme)
    } else if lower.starts_with("mindmap") {
        render_mindmap(source, theme)
    } else {
        Err(format!("Unsupported Mermaid diagram type: {first}"))
    }
}

fn svg_open(w: f32, h: f32, theme: &MermaidTheme) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w:.0}" height="{h:.0}" viewBox="0 0 {w:.0} {h:.0}" font-family="Segoe UI, Inter, Arial, sans-serif">
<defs>
  <marker id="arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
    <path d="M 0 1 L 10 5 L 0 9 z" fill="{border}"/>
  </marker>
  <marker id="arrow-accent" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
    <path d="M 0 1 L 10 5 L 0 9 z" fill="{accent}"/>
  </marker>
  <marker id="open-arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="8" markerHeight="8" orient="auto-start-reverse">
    <path d="M 1 1 L 9 5 L 1 9" fill="none" stroke="{border}" stroke-width="1.5"/>
  </marker>
  <marker id="diamond-fill" viewBox="0 0 12 12" refX="1" refY="6" markerWidth="9" markerHeight="9" orient="auto">
    <path d="M 0 6 L 6 1 L 12 6 L 6 11 z" fill="{border}"/>
  </marker>
  <marker id="diamond-open" viewBox="0 0 12 12" refX="1" refY="6" markerWidth="9" markerHeight="9" orient="auto">
    <path d="M 0 6 L 6 1 L 12 6 L 6 11 z" fill="{bg}" stroke="{border}" stroke-width="1.2"/>
  </marker>
  <marker id="triangle-open" viewBox="0 0 12 12" refX="11" refY="6" markerWidth="9" markerHeight="9" orient="auto-start-reverse">
    <path d="M 0 1 L 11 6 L 0 11 z" fill="{bg}" stroke="{border}" stroke-width="1.3"/>
  </marker>
</defs>
<rect width="100%" height="100%" rx="8" fill="{bg}"/>
"#,
        w = w.max(120.),
        h = h.max(80.),
        bg = theme.bg,
        border = theme.border,
        accent = theme.accent,
    )
}

fn text_width(s: &str, px: f32) -> f32 {
    s.chars().count() as f32 * px * 0.56 + 24.
}

// ---------------------------------------------------------------------------
// Flowchart / Graph
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Rect,
    Rounded,
    Stadium,
    Cylinder,
    Circle,
    Diamond,
    Hexagon,
    Parallelogram,
}

#[derive(Clone, Debug)]
struct FlowNode {
    #[allow(dead_code)]
    id: String,
    label: String,
    shape: Shape,
    layer: usize,
    order: usize,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    subgraph: Option<usize>,
}

#[derive(Clone, Debug)]
struct FlowEdge {
    from: usize,
    to: usize,
    label: String,
    dashed: bool,
    thick: bool,
    arrow: bool,
}

#[derive(Clone, Debug)]
struct Subgraph {
    title: String,
    nodes: Vec<usize>,
}

fn parse_node_token(raw: &str) -> (String, Option<String>, Shape) {
    let s = raw.trim().trim_end_matches(';').trim();
    let pairs: &[(&str, &str, Shape)] = &[
        ("([", "])", Shape::Stadium),
        ("[(", ")]", Shape::Cylinder),
        ("((", "))", Shape::Circle),
        ("{{", "}}", Shape::Hexagon),
        ("[/", "/]", Shape::Parallelogram),
        ("[", "]", Shape::Rect),
        ("(", ")", Shape::Rounded),
        ("{", "}", Shape::Diamond),
    ];
    for &(open, close, shape) in pairs {
        if let Some(idx) = s.find(open)
            && idx > 0
            && s.ends_with(close)
            && s.len() > idx + open.len() + close.len() - 1
        {
            let id = s[..idx].trim();
            let inner = &s[idx + open.len()..s.len() - close.len()];
            let label = inner.trim().trim_matches('"').replace("<br/>", "\n").replace("<br>", "\n");
            return (id.to_owned(), Some(label), shape);
        }
    }
    let id = s.split_whitespace().next().unwrap_or(s);
    (id.to_owned(), None, Shape::Rect)
}

fn split_flow_edge(line: &str) -> Option<(&str, &str, String, bool, bool, bool)> {
    // Check connectors ordered longest-first.
    let connectors: &[(&str, bool, bool, bool)] = &[
        ("-.->", true, false, true),
        ("==>", false, true, true),
        ("-->", false, false, true),
        ("---", false, false, false),
        ("-.-", true, false, false),
        ("===", false, true, false),
        ("->", false, false, true),
    ];
    // Handle `A -->|label| B` and `A -- label --> B`
    for &(conn, dashed, thick, arrow) in connectors {
        if let Some(pos) = line.find(conn) {
            let left = line[..pos].trim();
            let mut right = line[pos + conn.len()..].trim();
            let mut label = String::new();
            if let Some(after_pipe) = right.strip_prefix('|')
                && let Some(end_pipe) = after_pipe.find('|')
            {
                label = after_pipe[..end_pipe].trim().to_owned();
                right = after_pipe[end_pipe + 1..].trim();
            }
            if !left.is_empty() && !right.is_empty() {
                return Some((left, right, label, dashed, thick, arrow));
            }
        }
    }
    // `A -- label --> B`
    if let Some(arrow_pos) = line.find("-->")
        && let Some(dash_pos) = line[..arrow_pos].find("--")
    {
        let left = line[..dash_pos].trim();
        let label = line[dash_pos + 2..arrow_pos].trim().to_owned();
        let right = line[arrow_pos + 3..].trim();
        if !left.is_empty() && !right.is_empty() {
            return Some((left, right, label, false, false, true));
        }
    }
    None
}

fn ensure_flow_node(
    nodes: &mut Vec<FlowNode>,
    index: &mut HashMap<String, usize>,
    token: &str,
    subgraph: Option<usize>,
) -> usize {
    let (id, label, shape) = parse_node_token(token);
    if let Some(&i) = index.get(&id) {
        if let Some(lbl) = label {
            nodes[i].label = lbl;
            nodes[i].shape = shape;
        }
        if nodes[i].subgraph.is_none() {
            nodes[i].subgraph = subgraph;
        }
        return i;
    }
    let idx = nodes.len();
    let display = label.unwrap_or_else(|| id.clone());
    let longest_line = display.lines().map(|l| l.chars().count()).max().unwrap_or(1);
    let line_count = display.lines().count().max(1);
    let mut w = (longest_line as f32 * 8.2 + 30.).clamp(78., 260.);
    let mut h = (line_count as f32 * 18. + 22.).max(40.);
    if shape == Shape::Diamond {
        w = (w * 1.25).max(100.);
        h = (h * 1.55).max(64.);
    } else if shape == Shape::Circle {
        let d = w.max(h).min(110.);
        w = d;
        h = d;
    }
    nodes.push(FlowNode {
        id: id.clone(),
        label: display,
        shape,
        layer: 0,
        order: idx,
        x: 0.,
        y: 0.,
        w,
        h,
        subgraph,
    });
    index.insert(id, idx);
    idx
}

fn render_flowchart(lines: &[&str], theme: &MermaidTheme) -> Result<String, String> {
    let header_parts: Vec<&str> = lines[0].split_whitespace().collect();
    let dir = header_parts.get(1).copied().unwrap_or("TD").to_ascii_uppercase();
    let horizontal = matches!(dir.as_str(), "LR" | "RL");
    let reversed = matches!(dir.as_str(), "RL" | "BT");

    let mut nodes: Vec<FlowNode> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut edges: Vec<FlowEdge> = Vec::new();
    let mut subgraphs: Vec<Subgraph> = Vec::new();
    let mut sg_stack: Vec<usize> = Vec::new();

    for &raw in &lines[1..] {
        let line = raw.trim_end_matches(';').trim();
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("classdef ") || lower.starts_with("style ") || lower.starts_with("linkstyle ") || lower.starts_with("class ") {
            continue;
        }
        if lower.starts_with("subgraph ") {
            let title = line["subgraph ".len()..].trim().trim_matches('"').to_owned();
            let sg_id = subgraphs.len();
            subgraphs.push(Subgraph { title, nodes: Vec::new() });
            sg_stack.push(sg_id);
            continue;
        }
        if lower == "end" {
            sg_stack.pop();
            continue;
        }
        let cur_sg = sg_stack.last().copied();
        if let Some((left, right, label, dashed, thick, arrow)) = split_flow_edge(line) {
            let from = ensure_flow_node(&mut nodes, &mut index, left, cur_sg);
            let to = ensure_flow_node(&mut nodes, &mut index, right, cur_sg);
            edges.push(FlowEdge { from, to, label, dashed, thick, arrow });
        } else if !line.is_empty() {
            ensure_flow_node(&mut nodes, &mut index, line, cur_sg);
        }
    }

    if nodes.is_empty() {
        return Err("No nodes found in flowchart.".into());
    }
    for (i, n) in nodes.iter().enumerate() {
        if let Some(sg) = n.subgraph {
            subgraphs[sg].nodes.push(i);
        }
    }

    // Assign layers via longest path from roots (capped for cycles).
    let n = nodes.len();
    for _ in 0..n {
        let mut changed = false;
        for e in &edges {
            if e.from == e.to {
                continue;
            }
            let want = nodes[e.from].layer + 1;
            if want > nodes[e.to].layer && want < n {
                nodes[e.to].layer = want;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let max_layer = nodes.iter().map(|n| n.layer).max().unwrap_or(0);
    if reversed {
        for node in &mut nodes {
            node.layer = max_layer - node.layer;
        }
    }
    let mut by_layer: Vec<Vec<usize>> = vec![Vec::new(); max_layer + 1];
    for (i, node) in nodes.iter().enumerate() {
        by_layer[node.layer].push(i);
    }
    for (layer_idx, group) in by_layer.iter_mut().enumerate() {
        if layer_idx > 0 {
            let prev_orders: Vec<f32> = group
                .iter()
                .map(|&idx| {
                    let parents: Vec<usize> = edges.iter().filter(|e| e.to == idx).map(|e| e.from).collect();
                    if parents.is_empty() {
                        nodes[idx].order as f32
                    } else {
                        parents.iter().map(|&p| nodes[p].order as f32).sum::<f32>() / parents.len() as f32
                    }
                })
                .collect();
            let mut paired: Vec<(usize, f32)> = group.iter().copied().zip(prev_orders).collect();
            paired.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
            *group = paired.into_iter().map(|(idx, _)| idx).collect();
        }
        for (ord, &idx) in group.iter().enumerate() {
            nodes[idx].order = ord;
        }
    }

    let pad = 36.;
    let layer_gap = if horizontal { 64. } else { 54. };
    let node_gap = if horizontal { 32. } else { 36. };
    let mut max_extent = 0f32;
    let mut layer_sizes: Vec<f32> = Vec::with_capacity(by_layer.len());
    for group in &by_layer {
        let extent = if horizontal {
            group.iter().map(|&i| nodes[i].h).sum::<f32>() + node_gap * group.len().saturating_sub(1) as f32
        } else {
            group.iter().map(|&i| nodes[i].w).sum::<f32>() + node_gap * group.len().saturating_sub(1) as f32
        };
        max_extent = max_extent.max(extent);
        let thick = if horizontal {
            group.iter().map(|&i| nodes[i].w).fold(0f32, f32::max)
        } else {
            group.iter().map(|&i| nodes[i].h).fold(0f32, f32::max)
        };
        layer_sizes.push(thick);
    }

    let mut cursor = pad;
    for (li, group) in by_layer.iter().enumerate() {
        let thick = layer_sizes[li];
        let extent = if horizontal {
            group.iter().map(|&i| nodes[i].h).sum::<f32>() + node_gap * group.len().saturating_sub(1) as f32
        } else {
            group.iter().map(|&i| nodes[i].w).sum::<f32>() + node_gap * group.len().saturating_sub(1) as f32
        };
        let mut cross = pad + (max_extent - extent) / 2.;
        for &idx in group {
            if horizontal {
                nodes[idx].x = cursor + (thick - nodes[idx].w) / 2.;
                nodes[idx].y = cross;
                cross += nodes[idx].h + node_gap;
            } else {
                nodes[idx].x = cross;
                nodes[idx].y = cursor + (thick - nodes[idx].h) / 2.;
                cross += nodes[idx].w + node_gap;
            }
        }
        cursor += thick + layer_gap;
    }

    let total_w = if horizontal { cursor - layer_gap + pad } else { max_extent + pad * 2. };
    let total_h = if horizontal { max_extent + pad * 2. } else { cursor - layer_gap + pad };
    let mut svg = svg_open(total_w, total_h, theme);

    // Draw subgraphs behind nodes.
    for sg in &subgraphs {
        if sg.nodes.is_empty() {
            continue;
        }
        let min_x = sg.nodes.iter().map(|&i| nodes[i].x).fold(f32::MAX, f32::min) - 16.;
        let min_y = sg.nodes.iter().map(|&i| nodes[i].y).fold(f32::MAX, f32::min) - 28.;
        let max_x = sg.nodes.iter().map(|&i| nodes[i].x + nodes[i].w).fold(0f32, f32::max) + 16.;
        let max_y = sg.nodes.iter().map(|&i| nodes[i].y + nodes[i].h).fold(0f32, f32::max) + 16.;
        svg.push_str(&format!(
            r#"<rect x="{min_x:.1}" y="{min_y:.1}" width="{:.1}" height="{:.1}" rx="8" fill="{}" stroke="{}" stroke-dasharray="5 4" stroke-width="1.2"/>"#,
            max_x - min_x,
            max_y - min_y,
            theme.surface_alt,
            theme.border,
        ));
        svg.push_str(&format!(
            r#"<text x="{:.1}" y="{:.1}" font-size="11" font-weight="600" fill="{}">{}</text>"#,
            min_x + 10.,
            min_y + 17.,
            theme.muted,
            xml_escape(&sg.title),
        ));
    }

    // Draw edges.
    for e in &edges {
        let (a, b) = (&nodes[e.from], &nodes[e.to]);
        let (x1, y1, x2, y2, path) = if e.from == e.to {
            let sx = a.x + a.w;
            let sy = a.y + a.h * 0.35;
            let ex = a.x + a.w * 0.7;
            let ey = a.y;
            (sx, sy, ex, ey, format!("M {sx:.1} {sy:.1} C {:.1} {:.1}, {:.1} {:.1}, {ex:.1} {ey:.1}", sx + 38., sy - 10., ex + 26., ey - 32.))
        } else if horizontal {
            let (sx, sy, ex, ey) = if a.x <= b.x {
                (a.x + a.w, a.y + a.h / 2., b.x, b.y + b.h / 2.)
            } else {
                (a.x, a.y + a.h / 2., b.x + b.w, b.y + b.h / 2.)
            };
            let mx = (sx + ex) / 2.;
            (sx, sy, ex, ey, format!("M {sx:.1} {sy:.1} C {mx:.1} {sy:.1}, {mx:.1} {ey:.1}, {ex:.1} {ey:.1}"))
        } else {
            let (sx, sy, ex, ey) = if a.y <= b.y {
                (a.x + a.w / 2., a.y + a.h, b.x + b.w / 2., b.y)
            } else {
                (a.x + a.w / 2., a.y, b.x + b.w / 2., b.y + b.h)
            };
            let my = (sy + ey) / 2.;
            (sx, sy, ex, ey, format!("M {sx:.1} {sy:.1} C {sx:.1} {my:.1}, {ex:.1} {my:.1}, {ex:.1} {ey:.1}"))
        };
        let dash = if e.dashed { r#" stroke-dasharray="5 4""# } else { "" };
        let sw = if e.thick { "2.4" } else { "1.5" };
        let marker = if e.arrow { r#" marker-end="url(#arrow)""# } else { "" };
        svg.push_str(&format!(
            r#"<path d="{path}" fill="none" stroke="{}" stroke-width="{sw}"{dash}{marker}/>"#,
            theme.border
        ));
        if !e.label.is_empty() {
            let lx = (x1 + x2) / 2.;
            let ly = (y1 + y2) / 2.;
            let lw = text_width(&e.label, 11.) - 10.;
            svg.push_str(&format!(
                r#"<rect x="{:.1}" y="{:.1}" width="{lw:.1}" height="18" rx="4" fill="{}"/>"#,
                lx - lw / 2.,
                ly - 9.,
                theme.bg
            ));
            svg.push_str(&format!(
                r#"<text x="{lx:.1}" y="{:.1}" font-size="11" text-anchor="middle" fill="{}">{}</text>"#,
                ly + 4.,
                theme.muted,
                xml_escape(&e.label)
            ));
        }
    }

    // Draw nodes.
    for node in &nodes {
        let (x, y, w, h) = (node.x, node.y, node.w, node.h);
        let cx = x + w / 2.;
        let cy = y + h / 2.;
        let fill = theme.surface;
        let stroke = theme.accent;
        match node.shape {
            Shape::Rect => svg.push_str(&format!(r#"<rect x="{x:.1}" y="{y:.1}" width="{w:.1}" height="{h:.1}" rx="4" fill="{fill}" stroke="{stroke}" stroke-width="1.5"/>"#)),
            Shape::Rounded => svg.push_str(&format!(r#"<rect x="{x:.1}" y="{y:.1}" width="{w:.1}" height="{h:.1}" rx="12" fill="{fill}" stroke="{stroke}" stroke-width="1.5"/>"#)),
            Shape::Stadium => svg.push_str(&format!(r#"<rect x="{x:.1}" y="{y:.1}" width="{w:.1}" height="{h:.1}" rx="{:.1}" fill="{fill}" stroke="{stroke}" stroke-width="1.5"/>"#, h / 2.)),
            Shape::Circle => svg.push_str(&format!(r#"<circle cx="{cx:.1}" cy="{cy:.1}" r="{:.1}" fill="{fill}" stroke="{stroke}" stroke-width="1.5"/>"#, w.min(h) / 2.)),
            Shape::Diamond => svg.push_str(&format!(r#"<polygon points="{cx:.1},{y:.1} {:.1},{cy:.1} {cx:.1},{:.1} {x:.1},{cy:.1}" fill="{fill}" stroke="{stroke}" stroke-width="1.5"/>"#, x + w, y + h)),
            Shape::Hexagon => {
                let d = 14.;
                svg.push_str(&format!(
                    r#"<polygon points="{:.1},{y:.1} {:.1},{y:.1} {:.1},{cy:.1} {:.1},{:.1} {:.1},{:.1} {x:.1},{cy:.1}" fill="{fill}" stroke="{stroke}" stroke-width="1.5"/>"#,
                    x + d, x + w - d, x + w, x + w - d, y + h, x + d, y + h
                ));
            }
            Shape::Parallelogram => {
                let s = 12.;
                svg.push_str(&format!(
                    r#"<polygon points="{:.1},{y:.1} {:.1},{y:.1} {:.1},{:.1} {x:.1},{:.1}" fill="{fill}" stroke="{stroke}" stroke-width="1.5"/>"#,
                    x + s, x + w, x + w - s, y + h, y + h
                ));
            }
            Shape::Cylinder => {
                let ry = 7.;
                svg.push_str(&format!(
                    r#"<path d="M {x:.1} {:.1} A {:.1} {ry:.1} 0 0 1 {:.1} {:.1} L {:.1} {:.1} A {:.1} {ry:.1} 0 0 1 {x:.1} {:.1} Z" fill="{fill}" stroke="{stroke}" stroke-width="1.5"/>"#,
                    y + ry, w / 2., x + w, y + ry, x + w, y + h - ry, w / 2., y + h - ry
                ));
                svg.push_str(&format!(
                    r#"<ellipse cx="{cx:.1}" cy="{:.1}" rx="{:.1}" ry="{ry:.1}" fill="{fill}" stroke="{stroke}" stroke-width="1.5"/>"#,
                    y + ry, w / 2.
                ));
            }
        }
        let text_lines: Vec<&str> = node.label.lines().collect();
        let line_h = 16.;
        let start_y = cy - (text_lines.len() as f32 - 1.) * line_h / 2. + 4.5;
        for (i, line) in text_lines.iter().enumerate() {
            svg.push_str(&format!(
                r#"<text x="{cx:.1}" y="{:.1}" font-size="13" text-anchor="middle" fill="{}">{}</text>"#,
                start_y + i as f32 * line_h,
                theme.text,
                xml_escape(line)
            ));
        }
    }

    svg.push_str("</svg>");
    Ok(svg)
}

// ---------------------------------------------------------------------------
// Sequence Diagram
// ---------------------------------------------------------------------------

enum SeqEvent {
    Msg { from: usize, to: usize, text: String, dashed: bool, open: bool },
    Note { from: usize, to: usize, text: String },
    BlockLabel(String),
}

fn ensure_participant(list: &mut Vec<(String, String)>, idx: &mut HashMap<String, usize>, id: &str, alias: Option<&str>) -> usize {
    if let Some(&i) = idx.get(id) {
        if let Some(a) = alias {
            list[i].1 = a.to_owned();
        }
        return i;
    }
    let i = list.len();
    list.push((id.to_owned(), alias.unwrap_or(id).to_owned()));
    idx.insert(id.to_owned(), i);
    i
}

fn render_sequence(lines: &[&str], theme: &MermaidTheme) -> Result<String, String> {
    let mut parts: Vec<(String, String)> = Vec::new();
    let mut idx: HashMap<String, usize> = HashMap::new();
    let mut events: Vec<SeqEvent> = Vec::new();
    let arrows: &[(&str, bool, bool)] = &[("-->>", true, false), ("->>", false, false), ("-->", true, true), ("->", false, true), ("-x", false, true), ("--x", true, true)];

    for &raw in lines {
        let line = raw.trim();
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("participant ") || lower.starts_with("actor ") {
            let rest = line.split_once(' ').map_or("", |(_, r)| r).trim();
            if let Some((id, alias)) = rest.split_once(" as ") {
                ensure_participant(&mut parts, &mut idx, id.trim(), Some(alias.trim().trim_matches('"')));
            } else {
                ensure_participant(&mut parts, &mut idx, rest, None);
            }
            continue;
        }
        if lower.starts_with("note ") {
            if let Some((where_part, text)) = line.split_once(':') {
                let target = where_part.split_whitespace().last().unwrap_or("");
                let (a, b) = if let Some((l, r)) = target.split_once(',') {
                    (ensure_participant(&mut parts, &mut idx, l.trim(), None), ensure_participant(&mut parts, &mut idx, r.trim(), None))
                } else {
                    let p = ensure_participant(&mut parts, &mut idx, target, None);
                    (p, p)
                };
                events.push(SeqEvent::Note { from: a, to: b, text: text.trim().to_owned() });
            }
            continue;
        }
        if lower.starts_with("loop ") || lower.starts_with("alt ") || lower.starts_with("else") || lower.starts_with("opt ") || lower == "end" {
            events.push(SeqEvent::BlockLabel(line.to_owned()));
            continue;
        }
        if let Some((arrow, dashed, open)) = arrows.iter().find(|(a, _, _)| line.contains(*a)).copied()
            && let Some((lhs, rhs)) = line.split_once(arrow)
        {
            let from_id = lhs.trim();
            let (to_id, text) = match rhs.split_once(':') {
                Some((t, m)) => (t.trim(), m.trim().to_owned()),
                None => (rhs.trim(), String::new()),
            };
            let to_id = to_id.trim_end_matches(&['+', '-'][..]).trim();
            let from = ensure_participant(&mut parts, &mut idx, from_id, None);
            let to = ensure_participant(&mut parts, &mut idx, to_id, None);
            events.push(SeqEvent::Msg { from, to, text, dashed, open });
        }
    }

    if parts.is_empty() {
        return Err("No participants found in sequence diagram.".into());
    }
    let col_w = 156.;
    let pad = 36.;
    let head_h = 40.;
    let row_h = 46.;
    let w = (parts.len() as f32 * col_w).max(260.) + pad * 2.;
    let h = pad * 2. + head_h + 24. + events.len() as f32 * row_h + head_h;
    let cx = |i: usize| pad + col_w * (i as f32 + 0.5);
    let mut svg = svg_open(w, h, theme);

    for (i, (_, label)) in parts.iter().enumerate() {
        let x = cx(i);
        let bw = text_width(label, 13.).clamp(96., col_w - 16.);
        svg.push_str(&format!(
            r#"<line x1="{x:.1}" y1="{:.1}" x2="{x:.1}" y2="{:.1}" stroke="{}" stroke-dasharray="4 4" stroke-width="1.2"/>"#,
            pad + head_h, h - pad - head_h, theme.border
        ));
        for by in [pad, h - pad - head_h] {
            svg.push_str(&format!(
                r#"<rect x="{:.1}" y="{by:.1}" width="{bw:.1}" height="{head_h:.1}" rx="6" fill="{}" stroke="{}" stroke-width="1.4"/>"#,
                x - bw / 2., theme.surface, theme.accent
            ));
            svg.push_str(&format!(
                r#"<text x="{x:.1}" y="{:.1}" font-size="13" font-weight="600" text-anchor="middle" fill="{}">{}</text>"#,
                by + 25., theme.text, xml_escape(label)
            ));
        }
    }

    let mut y = pad + head_h + 28.;
    for ev in &events {
        match ev {
            SeqEvent::Msg { from, to, text, dashed, open } => {
                let (x1, x2) = (cx(*from), cx(*to));
                let dash = if *dashed { r#" stroke-dasharray="5 4""# } else { "" };
                let marker = if *open { r#" marker-end="url(#open-arrow)""# } else { r#" marker-end="url(#arrow)""# };
                if from == to {
                    svg.push_str(&format!(
                        r#"<path d="M {x1:.1} {y:.1} L {:.1} {y:.1} L {:.1} {:.1} L {x1:.1} {:.1}" fill="none" stroke="{}" stroke-width="1.5"{dash}{marker}/>"#,
                        x1 + 42., x1 + 42., y + 18., y + 18., theme.border
                    ));
                    if !text.is_empty() {
                        svg.push_str(&format!(r#"<text x="{:.1}" y="{:.1}" font-size="12" fill="{}">{}</text>"#, x1 + 48., y + 13., theme.text, xml_escape(text)));
                    }
                } else {
                    svg.push_str(&format!(r#"<line x1="{x1:.1}" y1="{y:.1}" x2="{x2:.1}" y2="{y:.1}" stroke="{}" stroke-width="1.5"{dash}{marker}/>"#, theme.border));
                    if !text.is_empty() {
                        let mx = (x1 + x2) / 2.;
                        svg.push_str(&format!(r#"<text x="{mx:.1}" y="{:.1}" font-size="12" text-anchor="middle" fill="{}">{}</text>"#, y - 6., theme.text, xml_escape(text)));
                    }
                }
            }
            SeqEvent::Note { from, to, text } => {
                let (x1, x2) = (cx(*from).min(cx(*to)), cx(*from).max(cx(*to)));
                let nw = text_width(text, 11.5).max(x2 - x1 + 32.).min(w - 20.);
                let nx = ((x1 + x2) / 2. - nw / 2.).max(10.);
                svg.push_str(&format!(r#"<rect x="{nx:.1}" y="{:.1}" width="{nw:.1}" height="28" rx="4" fill="{}" stroke="{}" stroke-width="1.1"/>"#, y - 14., theme.surface_alt, theme.series[2]));
                svg.push_str(&format!(r#"<text x="{:.1}" y="{:.1}" font-size="11.5" text-anchor="middle" fill="{}">{}</text>"#, nx + nw / 2., y + 4., theme.text, xml_escape(text)));
            }
            SeqEvent::BlockLabel(lbl) => {
                svg.push_str(&format!(r#"<line x1="20" y1="{y:.1}" x2="{:.1}" y2="{y:.1}" stroke="{}" stroke-dasharray="3 3" stroke-width="1"/>"#, w - 20., theme.muted));
                svg.push_str(&format!(r#"<text x="26" y="{:.1}" font-size="11" font-weight="600" fill="{}">{}</text>"#, y - 4., theme.accent, xml_escape(lbl)));
            }
        }
        y += row_h;
    }

    svg.push_str("</svg>");
    Ok(svg)
}

// ---------------------------------------------------------------------------
// State Diagram
// ---------------------------------------------------------------------------

fn render_state(lines: &[&str], theme: &MermaidTheme) -> Result<String, String> {
    let mut mapped = vec!["flowchart TD".to_owned()];
    let mut star_idx = 0usize;
    for &raw in lines {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("state ") || line == "{" || line == "}" {
            continue;
        }
        if let Some((lhs, rhs)) = line.split_once("-->") {
            let (l, r) = (lhs.trim(), rhs.trim());
            let (r, label) = match r.split_once(':') {
                Some((state, lbl)) => (state.trim(), lbl.trim()),
                None => (r, ""),
            };
            let l_tok = if l == "[*]" {
                star_idx += 1;
                format!("__start{star_idx}((●))")
            } else {
                format!("{l}({l})")
            };
            let r_tok = if r == "[*]" {
                star_idx += 1;
                format!("__end{star_idx}((◉))")
            } else {
                format!("{r}({r})")
            };
            if label.is_empty() {
                mapped.push(format!("{l_tok} --> {r_tok}"));
            } else {
                mapped.push(format!("{l_tok} -->|{label}| {r_tok}"));
            }
        }
    }
    let refs: Vec<&str> = mapped.iter().map(String::as_str).collect();
    render_flowchart(&refs, theme)
}

// ---------------------------------------------------------------------------
// Class Diagram & ER Diagram (box + relationship layout)
// ---------------------------------------------------------------------------

struct BoxEntity {
    name: String,
    members: Vec<String>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

fn render_boxes(entities: &mut [BoxEntity], rels: &[(usize, usize, String)], theme: &MermaidTheme) -> String {
    let cols = ((entities.len() as f32).sqrt().ceil() as usize).max(1);
    let (pad, gap_x, gap_y) = (36., 56., 48.);
    for e in entities.iter_mut() {
        let longest = e.members.iter().map(|m| m.chars().count()).max().unwrap_or(0).max(e.name.chars().count() + 2);
        e.w = (longest as f32 * 7.8 + 32.).clamp(130., 290.);
        e.h = 34. + (e.members.len().max(1) as f32) * 19. + 10.;
    }
    let mut col_w = vec![0f32; cols];
    let rows = entities.len().div_ceil(cols);
    let mut row_h = vec![0f32; rows];
    for (i, e) in entities.iter().enumerate() {
        col_w[i % cols] = col_w[i % cols].max(e.w);
        row_h[i / cols] = row_h[i / cols].max(e.h);
    }
    for (i, e) in entities.iter_mut().enumerate() {
        let (c, r) = (i % cols, i / cols);
        e.x = pad + col_w[..c].iter().sum::<f32>() + c as f32 * gap_x;
        e.y = pad + row_h[..r].iter().sum::<f32>() + r as f32 * gap_y;
    }
    let w = pad * 2. + col_w.iter().sum::<f32>() + cols.saturating_sub(1) as f32 * gap_x;
    let h = pad * 2. + row_h.iter().sum::<f32>() + rows.saturating_sub(1) as f32 * gap_y;
    let mut svg = svg_open(w, h, theme);

    for (a, b, label) in rels {
        let (ea, eb) = (&entities[*a], &entities[*b]);
        let (x1, y1) = (ea.x + ea.w / 2., ea.y + ea.h / 2.);
        let (x2, y2) = (eb.x + eb.w / 2., eb.y + eb.h / 2.);
        svg.push_str(&format!(r#"<line x1="{x1:.1}" y1="{y1:.1}" x2="{x2:.1}" y2="{y2:.1}" stroke="{}" stroke-width="1.5" marker-end="url(#arrow)"/>"#, theme.border));
        if !label.is_empty() {
            let (mx, my) = ((x1 + x2) / 2., (y1 + y2) / 2.);
            svg.push_str(&format!(r#"<text x="{mx:.1}" y="{:.1}" font-size="11" text-anchor="middle" fill="{}">{}</text>"#, my - 4., theme.muted, xml_escape(label)));
        }
    }
    for e in entities.iter() {
        svg.push_str(&format!(r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="6" fill="{}" stroke="{}" stroke-width="1.5"/>"#, e.x, e.y, e.w, e.h, theme.surface, theme.accent));
        svg.push_str(&format!(r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="30" rx="6" fill="{}"/>"#, e.x, e.y, e.w, theme.surface_alt));
        svg.push_str(&format!(r#"<line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{}" stroke-width="1"/>"#, e.x, e.y + 30., e.x + e.w, e.y + 30., theme.border));
        svg.push_str(&format!(r#"<text x="{:.1}" y="{:.1}" font-size="13" font-weight="600" text-anchor="middle" fill="{}">{}</text>"#, e.x + e.w / 2., e.y + 20., theme.text, xml_escape(&e.name)));
        for (mi, m) in e.members.iter().enumerate() {
            svg.push_str(&format!(r#"<text x="{:.1}" y="{:.1}" font-size="11.5" font-family="Consolas, monospace" fill="{}">{}</text>"#, e.x + 10., e.y + 49. + mi as f32 * 19., theme.muted, xml_escape(m)));
        }
    }
    svg.push_str("</svg>");
    svg
}

fn ensure_box<'a>(boxes: &mut Vec<BoxEntity>, idx: &mut HashMap<String, usize>, name: &str) -> usize {
    if let Some(&i) = idx.get(name) {
        return i;
    }
    let i = boxes.len();
    boxes.push(BoxEntity { name: name.to_owned(), members: Vec::new(), x: 0., y: 0., w: 0., h: 0. });
    idx.insert(name.to_owned(), i);
    i
}

fn render_class(lines: &[&str], theme: &MermaidTheme) -> Result<String, String> {
    let mut boxes: Vec<BoxEntity> = Vec::new();
    let mut idx: HashMap<String, usize> = HashMap::new();
    let mut rels: Vec<(usize, usize, String)> = Vec::new();
    let mut current: Option<usize> = None;
    let ops = ["<|--", "--|>", "*--", "--*", "o--", "--o", "..>", "<..", "-->", "<--", "--"];

    for &raw in lines {
        let line = raw.trim();
        if let Some(cur) = current {
            if line == "}" {
                current = None;
            } else if !line.is_empty() {
                boxes[cur].members.push(line.to_owned());
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("class ") {
            let name = rest.trim_end_matches('{').trim();
            let id = ensure_box(&mut boxes, &mut idx, name);
            if rest.contains('{') && !rest.contains('}') {
                current = Some(id);
            }
            continue;
        }
        if let Some(op) = ops.iter().find(|o| line.contains(**o)).copied()
            && let Some((lhs, rhs)) = line.split_once(op)
        {
            let (r, label) = match rhs.split_once(':') {
                Some((n, l)) => (n.trim(), l.trim().to_owned()),
                None => (rhs.trim(), String::new()),
            };
            let a = ensure_box(&mut boxes, &mut idx, lhs.trim());
            let b = ensure_box(&mut boxes, &mut idx, r);
            rels.push((a, b, label));
            continue;
        }
        if let Some((name, member)) = line.split_once(':') {
            let id = ensure_box(&mut boxes, &mut idx, name.trim());
            boxes[id].members.push(member.trim().to_owned());
        }
    }
    if boxes.is_empty() {
        return Err("No classes found in classDiagram.".into());
    }
    Ok(render_boxes(&mut boxes, &rels, theme))
}

fn render_er(lines: &[&str], theme: &MermaidTheme) -> Result<String, String> {
    let mut boxes: Vec<BoxEntity> = Vec::new();
    let mut idx: HashMap<String, usize> = HashMap::new();
    let mut rels: Vec<(usize, usize, String)> = Vec::new();
    let mut current: Option<usize> = None;
    for &raw in lines {
        let line = raw.trim();
        if let Some(cur) = current {
            if line == "}" {
                current = None;
            } else if !line.is_empty() {
                boxes[cur].members.push(line.to_owned());
            }
            continue;
        }
        if line.ends_with('{') {
            let name = line.trim_end_matches('{').trim();
            current = Some(ensure_box(&mut boxes, &mut idx, name));
            continue;
        }
        if let Some((left, rest)) = line.split_once("||").or_else(|| line.split_once("}o")).or_else(|| line.split_once("}|"))
            && let Some((card_and_right, label)) = rest.split_once(':')
        {
            let right = card_and_right.split_whitespace().last().unwrap_or("");
            if !left.trim().is_empty() && !right.is_empty() {
                let a = ensure_box(&mut boxes, &mut idx, left.trim());
                let b = ensure_box(&mut boxes, &mut idx, right);
                rels.push((a, b, label.trim().trim_matches('"').to_owned()));
            }
        }
    }
    if boxes.is_empty() {
        return Err("No entities found in erDiagram.".into());
    }
    Ok(render_boxes(&mut boxes, &rels, theme))
}

// ---------------------------------------------------------------------------
// Pie Chart
// ---------------------------------------------------------------------------

fn render_pie(lines: &[&str], theme: &MermaidTheme) -> Result<String, String> {
    let mut title = String::new();
    let mut slices: Vec<(String, f64)> = Vec::new();
    for &raw in lines {
        if raw.to_ascii_lowercase().starts_with("title ") {
            title = raw[6..].trim().to_owned();
        } else if let Some((k, v)) = raw.split_once(':')
            && let Ok(num) = v.trim().parse::<f64>()
            && num > 0.
        {
            slices.push((k.trim().trim_matches('"').to_owned(), num));
        }
    }
    if slices.is_empty() {
        return Err("No slices found in pie chart.".into());
    }
    let total: f64 = slices.iter().map(|(_, v)| *v).sum();
    let (w, h) = (500., 280. + if title.is_empty() { 0. } else { 26. });
    let (cx, cy, r) = (150., 145. + if title.is_empty() { 0. } else { 22. }, 96.);
    let mut svg = svg_open(w, h, theme);
    if !title.is_empty() {
        svg.push_str(&format!(r#"<text x="{:.1}" y="28" font-size="15" font-weight="600" text-anchor="middle" fill="{}">{}</text>"#, w / 2., theme.text, xml_escape(&title)));
    }
    let mut angle = -std::f64::consts::FRAC_PI_2;
    for (i, (label, val)) in slices.iter().enumerate() {
        let color = theme.series[i % theme.series.len()];
        let frac = *val / total;
        let sweep = frac * std::f64::consts::TAU;
        if slices.len() == 1 {
            svg.push_str(&format!(r#"<circle cx="{cx:.1}" cy="{cy:.1}" r="{r:.1}" fill="{color}" stroke="{}" stroke-width="1.5"/>"#, theme.bg));
        } else {
            let (x1, y1) = (cx as f64 + r as f64 * angle.cos(), cy as f64 + r as f64 * angle.sin());
            let next = angle + sweep;
            let (x2, y2) = (cx as f64 + r as f64 * next.cos(), cy as f64 + r as f64 * next.sin());
            let large = if sweep > std::f64::consts::PI { 1 } else { 0 };
            svg.push_str(&format!(
                r#"<path d="M {cx:.1} {cy:.1} L {x1:.1} {y1:.1} A {r:.1} {r:.1} 0 {large} 1 {x2:.1} {y2:.1} Z" fill="{color}" stroke="{}" stroke-width="1.5"/>"#,
                theme.bg
            ));
        }
        let ly = 80. + i as f32 * 24. + if title.is_empty() { 0. } else { 20. };
        svg.push_str(&format!(r#"<rect x="290" y="{:.1}" width="14" height="14" rx="3" fill="{color}"/>"#, ly - 11.));
        svg.push_str(&format!(
            r#"<text x="312" y="{ly:.1}" font-size="12.5" fill="{}">{} ({:.1}%)</text>"#,
            theme.text,
            xml_escape(label),
            frac * 100.
        ));
        angle += sweep;
    }
    svg.push_str("</svg>");
    Ok(svg)
}

// ---------------------------------------------------------------------------
// Gantt Chart
// ---------------------------------------------------------------------------

fn render_gantt(lines: &[&str], theme: &MermaidTheme) -> Result<String, String> {
    let mut title = String::new();
    let mut section = String::new();
    let mut tasks: Vec<(String, String, usize)> = Vec::new();
    for &raw in lines {
        let lower = raw.to_ascii_lowercase();
        if lower.starts_with("title ") {
            title = raw[6..].trim().to_owned();
        } else if lower.starts_with("section ") {
            section = raw[8..].trim().to_owned();
        } else if lower.starts_with("dateformat ") || lower.starts_with("axisformat ") {
            continue;
        } else if let Some((name, _)) = raw.split_once(':') {
            tasks.push((section.clone(), name.trim().to_owned(), tasks.len()));
        }
    }
    if tasks.is_empty() {
        return Err("No tasks found in gantt chart.".into());
    }
    let row_h = 30.;
    let label_w = 180.;
    let chart_w = 380.;
    let pad = 28.;
    let top = if title.is_empty() { pad } else { pad + 30. };
    let h = top + tasks.len() as f32 * row_h + pad;
    let w = pad + label_w + chart_w + pad;
    let mut svg = svg_open(w, h, theme);
    if !title.is_empty() {
        svg.push_str(&format!(r#"<text x="{:.1}" y="28" font-size="15" font-weight="600" text-anchor="middle" fill="{}">{}</text>"#, w / 2., theme.text, xml_escape(&title)));
    }
    let step = chart_w / tasks.len().max(1) as f32;
    for (i, (sec, name, _)) in tasks.iter().enumerate() {
        let y = top + i as f32 * row_h;
        let color = theme.series[i % theme.series.len()];
        let label = if sec.is_empty() { name.clone() } else { format!("{sec}: {name}") };
        svg.push_str(&format!(r#"<line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{}" stroke-width="0.6"/>"#, pad + label_w, y + row_h - 4., w - pad, y + row_h - 4., theme.surface_alt));
        svg.push_str(&format!(r#"<text x="{:.1}" y="{:.1}" font-size="11.5" text-anchor="end" fill="{}">{}</text>"#, pad + label_w - 10., y + 17., theme.text, xml_escape(&label)));
        let bx = pad + label_w + i as f32 * step * 0.7;
        let bw = (step * 1.4).max(36.).min(w - pad - bx);
        svg.push_str(&format!(r#"<rect x="{bx:.1}" y="{:.1}" width="{bw:.1}" height="18" rx="4" fill="{color}"/>"#, y + 4.));
    }
    svg.push_str("</svg>");
    Ok(svg)
}

// ---------------------------------------------------------------------------
// Git Graph
// ---------------------------------------------------------------------------

fn render_gitgraph(lines: &[&str], theme: &MermaidTheme) -> Result<String, String> {
    let mut branches: Vec<String> = vec!["main".into()];
    let mut cur_branch = 0usize;
    let mut commits: Vec<(usize, String)> = Vec::new();
    for &raw in lines {
        let parts: Vec<&str> = raw.split_whitespace().collect();
        match parts.first().copied().unwrap_or("").to_ascii_lowercase().as_str() {
            "branch" if parts.len() >= 2 => {
                let name = parts[1].to_owned();
                if let Some(i) = branches.iter().position(|b| b == &name) {
                    cur_branch = i;
                } else {
                    branches.push(name);
                    cur_branch = branches.len() - 1;
                }
            }
            "checkout" | "switch" if parts.len() >= 2 => {
                if let Some(i) = branches.iter().position(|b| b == parts[1]) {
                    cur_branch = i;
                }
            }
            "commit" => {
                let id = raw.split("id:").nth(1).map(|s| s.trim().trim_matches('"').split_whitespace().next().unwrap_or("").to_owned()).unwrap_or_default();
                commits.push((cur_branch, id));
            }
            "merge" if parts.len() >= 2 => {
                commits.push((cur_branch, format!("merge {}", parts[1])));
            }
            _ => {}
        }
    }
    if commits.is_empty() {
        return Err("No commits found in gitGraph.".into());
    }
    let (pad, lane_h, step_x) = (40., 40., 64.);
    let w = (pad * 2. + 80. + commits.len() as f32 * step_x).max(280.);
    let h = pad * 2. + branches.len().max(1) as f32 * lane_h;
    let mut svg = svg_open(w, h, theme);
    for (bi, name) in branches.iter().enumerate() {
        let y = pad + bi as f32 * lane_h;
        let color = theme.series[bi % theme.series.len()];
        svg.push_str(&format!(r#"<line x1="{:.1}" y1="{y:.1}" x2="{:.1}" y2="{y:.1}" stroke="{color}" stroke-width="2" opacity="0.45"/>"#, pad + 60., w - pad));
        svg.push_str(&format!(r#"<text x="{pad:.1}" y="{:.1}" font-size="11.5" font-weight="600" fill="{color}">{}</text>"#, y + 4., xml_escape(name)));
    }
    for (ci, (bi, id)) in commits.iter().enumerate() {
        let x = pad + 88. + ci as f32 * step_x;
        let y = pad + *bi as f32 * lane_h;
        let color = theme.series[*bi % theme.series.len()];
        if let Some((prev_b, _)) = ci.checked_sub(1).and_then(|p| commits.get(p))
            && prev_b != bi
        {
            let px = pad + 88. + (ci - 1) as f32 * step_x;
            let py = pad + *prev_b as f32 * lane_h;
            svg.push_str(&format!(r#"<path d="M {px:.1} {py:.1} C {:.1} {py:.1}, {:.1} {y:.1}, {x:.1} {y:.1}" fill="none" stroke="{color}" stroke-width="2"/>"#, (px + x) / 2., (px + x) / 2.));
        }
        svg.push_str(&format!(r#"<circle cx="{x:.1}" cy="{y:.1}" r="7" fill="{color}" stroke="{}" stroke-width="2"/>"#, theme.bg));
        if !id.is_empty() {
            svg.push_str(&format!(r#"<text x="{x:.1}" y="{:.1}" font-size="10" text-anchor="middle" fill="{}">{}</text>"#, y + 20., theme.muted, xml_escape(id)));
        }
    }
    svg.push_str("</svg>");
    Ok(svg)
}

// ---------------------------------------------------------------------------
// Mindmap (indented hierarchy tree)
// ---------------------------------------------------------------------------

fn render_mindmap(source: &str, theme: &MermaidTheme) -> Result<String, String> {
    let mut nodes: Vec<(usize, String)> = Vec::new();
    let mut started = false;
    for raw in source.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with("%%") {
            continue;
        }
        if !started {
            started = true;
            continue;
        }
        let indent = raw.chars().take_while(|c| c.is_whitespace()).count();
        let label = trimmed.trim_matches(&['(', ')', '[', ']', '{', '}'][..]).trim().to_owned();
        nodes.push((indent, label));
    }
    if nodes.is_empty() {
        return Err("No nodes found in mindmap.".into());
    }
    let min_indent = nodes.iter().map(|(i, _)| *i).min().unwrap_or(0);
    let mut depths = Vec::with_capacity(nodes.len());
    for (ind, _) in &nodes {
        depths.push((*ind - min_indent) / 2);
    }
    let max_depth = depths.iter().copied().max().unwrap_or(0);
    let (pad, col_w, row_h) = (32., 168., 38.);
    let w = pad * 2. + (max_depth + 1) as f32 * col_w + 40.;
    let h = pad * 2. + nodes.len() as f32 * row_h;
    let mut svg = svg_open(w, h, theme);
    let mut last_at_depth: HashMap<usize, (f32, f32)> = HashMap::new();
    for (i, (_, label)) in nodes.iter().enumerate() {
        let d = depths[i];
        let x = pad + d as f32 * col_w;
        let y = pad + i as f32 * row_h;
        let bw = text_width(label, 12.5).clamp(80., col_w - 24.);
        if d > 0
            && let Some(&(px, py)) = last_at_depth.get(&(d - 1))
        {
            let mx = (px + x) / 2.;
            svg.push_str(&format!(r#"<path d="M {px:.1} {py:.1} C {mx:.1} {py:.1}, {mx:.1} {:.1}, {x:.1} {:.1}" fill="none" stroke="{}" stroke-width="1.5"/>"#, y + 14., y + 14., theme.border));
        }
        let color = theme.series[d % theme.series.len()];
        svg.push_str(&format!(r#"<rect x="{x:.1}" y="{y:.1}" width="{bw:.1}" height="28" rx="14" fill="{}" stroke="{color}" stroke-width="1.6"/>"#, theme.surface));
        svg.push_str(&format!(r#"<text x="{:.1}" y="{:.1}" font-size="12.5" text-anchor="middle" fill="{}">{}</text>"#, x + bw / 2., y + 18.5, theme.text, xml_escape(label)));
        last_at_depth.insert(d, (x + bw, y + 14.));
    }
    svg.push_str("</svg>");
    Ok(svg)
}
