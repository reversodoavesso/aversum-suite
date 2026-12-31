//! Serializable document models shared by all 8 creative apps and **Gravora Engine**.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Tablen Codex — balancing spreadsheets, narrative, dialogues & scripts
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CodexTable {
    pub name: String,
    pub columns: Vec<String>,
    pub rows: Vec<BTreeMap<String, serde_json::Value>>,
}

impl CodexTable {
    /// Export the table as RFC 4180 CSV.
    pub fn to_csv(&self) -> String {
        let mut out = String::new();
        out.push_str(&self.columns.iter().map(|c| csv_escape(c)).collect::<Vec<_>>().join(","));
        out.push('\n');
        for row in &self.rows {
            let line = self
                .columns
                .iter()
                .map(|c| match row.get(c) {
                    None | Some(serde_json::Value::Null) => String::new(),
                    Some(serde_json::Value::String(s)) => csv_escape(s),
                    Some(v) => csv_escape(&v.to_string()),
                })
                .collect::<Vec<_>>()
                .join(",");
            out.push_str(&line);
            out.push('\n');
        }
        out
    }

    /// Parse a CSV string into a [`CodexTable`], inferring numbers and booleans where appropriate.
    pub fn from_csv(name: impl Into<String>, csv: &str) -> Self {
        let mut lines = csv.lines().filter(|l| !l.trim().is_empty());
        let columns = lines.next().map(parse_csv_line).unwrap_or_default();
        let mut rows = Vec::new();
        for line in lines {
            let fields = parse_csv_line(line);
            let mut row = BTreeMap::new();
            for (i, col) in columns.iter().enumerate() {
                let raw = fields.get(i).map(|s| s.as_str()).unwrap_or("");
                let val = if raw.trim_start().starts_with('=') {
                    serde_json::Value::String(raw.to_owned())
                } else if let Ok(n) = raw.trim().parse::<i64>() {
                    serde_json::Value::Number(n.into())
                } else if let Ok(f) = raw.trim().parse::<f64>()
                    && let Some(num) = serde_json::Number::from_f64(f)
                {
                    serde_json::Value::Number(num)
                } else if raw.eq_ignore_ascii_case("true") {
                    serde_json::Value::Bool(true)
                } else if raw.eq_ignore_ascii_case("false") {
                    serde_json::Value::Bool(false)
                } else {
                    serde_json::Value::String(raw.to_owned())
                };
                row.insert(col.clone(), val);
            }
            rows.push(row);
        }
        Self { name: name.into(), columns, rows }
    }
}

fn csv_escape(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_owned()
    }
}

fn parse_csv_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars().peekable();
    let mut in_quotes = false;
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cur.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(c);
            }
        } else if c == '"' {
            in_quotes = true;
        } else if c == ',' {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    out.push(cur);
    out
}

/// One selectable answer of a branching [`DialogueEntry`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialogueChoice {
    /// Text shown to the player.
    pub text: String,
    /// Id of the entry this choice leads to; `None` ends the conversation.
    #[serde(default)]
    pub next_id: Option<String>,
    /// Formula that must be non-zero for the choice to be offered (see `creative::dialogue`).
    #[serde(default)]
    pub condition: Option<String>,
}

/// One line of game dialogue: a node of the Tablen Codex dialogue graph.
///
/// An entry with `choices` branches (its `next_id` is then ignored); otherwise `next_id` continues.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialogueEntry {
    /// Id other entries link to; unique and not empty in a valid document.
    pub id: String,
    /// Who says the line; empty for narration.
    pub speaker: String,
    /// The spoken text; may span several lines.
    pub line: String,
    /// Id of the entry that follows a linear entry; `None` ends the conversation.
    #[serde(default)]
    pub next_id: Option<String>,
    /// Answers offered after the line; empty for a linear entry.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<DialogueChoice>,
    /// Formula that must be non-zero for the entry to be shown; a false entry is skipped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    /// Variable assignments applied when the entry is entered, e.g. `gold += 10`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<String>,
    /// Free labels; the tag `start` marks an extra entry point of the graph.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Writer notes, never shown in game.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

impl DialogueEntry {
    /// Create a linear entry with no link, choices, condition or effects.
    pub fn new(id: impl Into<String>, speaker: impl Into<String>, line: impl Into<String>) -> Self {
        Self { id: id.into(), speaker: speaker.into(), line: line.into(), ..Self::default() }
    }

    /// True when the entry offers choices instead of continuing through `next_id`.
    pub fn is_branching(&self) -> bool {
        !self.choices.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CodexDoc {
    pub title: String,
    #[serde(default)]
    pub tables: Vec<CodexTable>,
    /// Dialogue entries in list order; edited, validated and played through `creative::dialogue`.
    #[serde(default)]
    pub dialogues: Vec<DialogueEntry>,
}

impl CodexDoc {
    pub fn new(title: impl Into<String>) -> Self {
        Self { title: title.into(), tables: Vec::new(), dialogues: Vec::new() }
    }

    pub fn add_table(&mut self, name: impl Into<String>, columns: Vec<String>) {
        self.tables.push(CodexTable { name: name.into(), columns, rows: Vec::new() });
    }

    /// Append a linear dialogue entry with the given id (see `creative::dialogue::add_entry` for generated ids).
    pub fn add_dialogue(&mut self, id: impl Into<String>, speaker: impl Into<String>, line: impl Into<String>, next_id: Option<String>) {
        self.dialogues.push(DialogueEntry { next_id, ..DialogueEntry::new(id, speaker, line) });
    }

    /// Export compact JSON compatible with Gravora Engine's data-driven tables.
    pub fn to_engine_json(&self) -> serde_json::Value {
        serde_json::json!({
            "schema": "gravora.codex.v1",
            "title": self.title,
            "tables": self.tables,
            "dialogues": self.dialogues,
        })
    }
}

// ---------------------------------------------------------------------------
// Plandra CAD — parametric 2D floorplans, interiors & roads
// ---------------------------------------------------------------------------

/// Layer of the walls and their endpoints.
pub const PLAN_LAYER_WALLS: &str = "walls";
/// Layer of the labelled room rectangles.
pub const PLAN_LAYER_ROOMS: &str = "rooms";
/// Layer of the roads.
pub const PLAN_LAYER_ROADS: &str = "roads";
/// Layer of the door and window openings.
pub const PLAN_LAYER_OPENINGS: &str = "openings";
/// Layer of the furniture and fixture blocks.
pub const PLAN_LAYER_FIXTURES: &str = "fixtures";
/// Layer of the manual dimension lines.
pub const PLAN_LAYER_DIMENSIONS: &str = "dimensions";
/// Every standard floorplan layer, in the order a new document lists them.
pub const PLAN_LAYERS: [&str; 6] = [PLAN_LAYER_WALLS, PLAN_LAYER_ROOMS, PLAN_LAYER_ROADS, PLAN_LAYER_OPENINGS, PLAN_LAYER_FIXTURES, PLAN_LAYER_DIMENSIONS];

/// Plan-space point in metres (X to the right, Y up).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Point2 {
    /// Metres to the right.
    pub x: f32,
    /// Metres up.
    pub y: f32,
}

/// Straight wall drawn by its centre-line from `a` to `b`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FloorplanWall {
    /// Unique id, such as `wall-3`.
    pub id: String,
    /// Start of the centre-line.
    pub a: Point2,
    /// End of the centre-line.
    pub b: Point2,
    /// Thickness across the centre-line.
    pub thickness_m: f32,
    /// Height above the floor.
    pub height_m: f32,
}

/// Labelled axis-aligned room rectangle; `origin` is its corner with the smallest X and Y.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FloorplanRoom {
    /// Unique id, such as `room-1`.
    pub id: String,
    /// Name shown in the plan.
    pub label: String,
    /// Corner with the smallest X and Y.
    pub origin: Point2,
    /// Size along X.
    pub width_m: f32,
    /// Size along Y.
    pub depth_m: f32,
}

impl FloorplanRoom {
    /// Floor area of the rectangle in square metres.
    pub fn area_m2(&self) -> f32 {
        (self.width_m.max(0.0)) * (self.depth_m.max(0.0))
    }

    /// Length of the rectangle's outline in metres.
    pub fn perimeter_m(&self) -> f32 {
        2.0 * (self.width_m.max(0.0) + self.depth_m.max(0.0))
    }
}

/// What an opening in a wall is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OpeningKind {
    /// A door: it reaches the floor and has a leaf that swings.
    #[default]
    Door,
    /// A window: it sits on a sill.
    Window,
}

fn default_opening_height_m() -> f32 {
    2.1
}

/// Door or window cut into a wall: it takes `offset_m ..= offset_m + width_m` along the wall, measured from the wall's `a`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FloorplanOpening {
    /// Unique id, such as `opening-2`.
    pub id: String,
    /// Id of the wall the opening is cut into.
    pub wall_id: String,
    /// Door or window.
    #[serde(default)]
    pub kind: OpeningKind,
    /// Distance from the wall's `a` to the nearer edge of the opening.
    pub offset_m: f32,
    /// Width along the wall.
    pub width_m: f32,
    /// Clear height of the opening, from the sill to the lintel.
    #[serde(default = "default_opening_height_m")]
    pub height_m: f32,
    /// Height of the sill above the floor (zero for a door).
    #[serde(default)]
    pub sill_m: f32,
    /// A door's hinge is on the edge nearer `a`; `true` puts it on the edge nearer `b`.
    #[serde(default)]
    pub hinge_at_end: bool,
    /// A door's leaf opens to the left of `a -> b`; `true` opens it to the right.
    #[serde(default)]
    pub swing_right: bool,
}

/// Manual dimension measuring `a .. b`; its line is drawn `offset_m` to the left of `a -> b` (negative: to the right).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FloorplanDimension {
    /// Unique id, such as `dimension-1`.
    pub id: String,
    /// First measured point.
    pub a: Point2,
    /// Second measured point.
    pub b: Point2,
    /// Distance of the dimension line from `a -> b`, positive to its left.
    #[serde(default)]
    pub offset_m: f32,
}

/// Road drawn by its centre-line, with one width.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FloorplanRoad {
    /// Unique id, such as `road-1`.
    pub id: String,
    /// Points of the centre-line, at least two.
    #[serde(default)]
    pub points: Vec<Point2>,
    /// Width across the centre-line.
    pub width_m: f32,
}

/// Furniture or fixture block: a `width_m` by `depth_m` rectangle centred on `origin`, turned counter-clockwise by `rotation_deg`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FloorplanFixture {
    /// Unique id, such as `fixture-4`.
    pub id: String,
    /// Catalogue key such as `bed_double`, or any other word for a custom block.
    pub kind: String,
    /// Name shown in the plan; may be empty.
    #[serde(default)]
    pub label: String,
    /// Centre of the block.
    pub origin: Point2,
    /// Size along the block's own X, before it is turned.
    pub width_m: f32,
    /// Size along the block's own Y, before it is turned.
    pub depth_m: f32,
    /// Counter-clockwise turn in degrees, in `[0, 360)`.
    #[serde(default)]
    pub rotation_deg: f32,
}

/// Floorplan document of Plandra CAD, in metres with Y up. `creative::plan_edit` edits it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FloorplanDoc {
    /// Title of the plan.
    pub title: String,
    /// Spacing of the snap grid.
    pub snap_grid_m: f32,
    /// Names of the layers, in the order the layer list shows them.
    #[serde(default)]
    pub layers: Vec<String>,
    /// The walls.
    #[serde(default)]
    pub walls: Vec<FloorplanWall>,
    /// The labelled room rectangles.
    #[serde(default)]
    pub rooms: Vec<FloorplanRoom>,
    /// The doors and windows.
    #[serde(default)]
    pub openings: Vec<FloorplanOpening>,
    /// The manual dimension lines.
    #[serde(default)]
    pub dimensions: Vec<FloorplanDimension>,
    /// The roads.
    #[serde(default)]
    pub roads: Vec<FloorplanRoad>,
    /// The furniture and fixture blocks.
    #[serde(default)]
    pub fixtures: Vec<FloorplanFixture>,
}

impl Default for FloorplanDoc {
    fn default() -> Self {
        Self {
            title: "Nova Planta".into(),
            snap_grid_m: 0.5,
            layers: PLAN_LAYERS.iter().map(|l| (*l).to_owned()).collect(),
            walls: Vec::new(),
            rooms: Vec::new(),
            openings: Vec::new(),
            dimensions: Vec::new(),
            roads: Vec::new(),
            fixtures: Vec::new(),
        }
    }
}

impl FloorplanDoc {
    /// Sum of the areas of the room rectangles in square metres.
    pub fn total_area_m2(&self) -> f32 {
        self.rooms.iter().map(FloorplanRoom::area_m2).sum()
    }
}

// ---------------------------------------------------------------------------
// Cromel Surface — PBR materials & timecycle color grading
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SurfaceChannels {
    pub albedo: Option<String>,
    pub normal: Option<String>,
    pub roughness: Option<String>,
    pub metallic: Option<String>,
    pub ao: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColorGrade {
    pub exposure: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub temperature: f32,
}

impl Default for ColorGrade {
    fn default() -> Self {
        Self { exposure: 0.0, contrast: 1.0, saturation: 1.0, temperature: 0.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BrushStroke {
    pub color: String,
    pub radius: f32,
    pub opacity: f32,
    #[serde(default)]
    pub eraser: bool,
    #[serde(default)]
    pub points: Vec<Point2>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SurfaceLayer {
    pub id: String,
    pub name: String,
    #[serde(default = "vector_default_visible")]
    pub visible: bool,
    #[serde(default = "vector_default_opacity")]
    pub opacity: f32,
    #[serde(default)]
    pub strokes: Vec<BrushStroke>,
}

fn default_canvas_size() -> [u32; 2] {
    [512, 512]
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SurfaceDoc {
    /// Original compressed image, base64. History entries share the allocation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raster: Option<std::sync::Arc<str>>,
    pub name: String,
    pub channels: SurfaceChannels,
    pub grade: ColorGrade,
    #[serde(default = "default_canvas_size")]
    pub canvas_size: [u32; 2],
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<SurfaceLayer>,
}

// ---------------------------------------------------------------------------
// Glifora Vector — artboards, shapes/paths, text & SVG export
// ---------------------------------------------------------------------------

fn vector_default_opacity() -> f32 {
    1.0
}

fn vector_default_visible() -> bool {
    true
}

fn vector_default_font_size() -> f32 {
    16.0
}

fn vector_default_text_fill() -> String {
    "#000000".into()
}

/// Rule deciding which regions of a self-overlapping path are filled (SVG `fill-rule`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FillRule {
    /// A point is inside when the winding number of the outline around it is not zero.
    #[default]
    NonZero,
    /// A point is inside when a ray from it crosses the outline an odd number of times.
    EvenOdd,
}

/// Horizontal anchoring of a text line relative to its `x` (SVG `text-anchor`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextAnchor {
    /// The text starts at `x`.
    #[default]
    Start,
    /// The text is centred on `x`.
    Middle,
    /// The text ends at `x`.
    End,
}

/// One filled and/or stroked shape of a [`VectorDoc`]; `d` is SVG path data in document px (Y down).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VectorPath {
    /// Identifier, unique within the document.
    pub id: String,
    /// SVG path data in document px.
    pub d: String,
    /// Fill paint as a CSS colour, or `none`.
    pub fill: String,
    /// Stroke paint as a CSS colour, or `none`.
    pub stroke: String,
    /// Stroke width in document px.
    pub stroke_width: f32,
    /// Layer name shown in the layer list; empty means "show the id".
    #[serde(default)]
    pub name: String,
    /// Element opacity in `0.0..=1.0`.
    #[serde(default = "vector_default_opacity")]
    pub opacity: f32,
    /// Hidden elements are neither rendered nor hit-tested.
    #[serde(default = "vector_default_visible")]
    pub visible: bool,
    /// Locked elements are rendered but cannot be picked on the canvas.
    #[serde(default)]
    pub locked: bool,
    /// Fill rule used by the renderer and by hit-testing.
    #[serde(default)]
    pub fill_rule: FillRule,
}

impl Default for VectorPath {
    fn default() -> Self {
        Self {
            id: String::new(),
            d: String::new(),
            fill: "#000000".into(),
            stroke: "none".into(),
            stroke_width: 1.0,
            name: String::new(),
            opacity: 1.0,
            visible: true,
            locked: false,
            fill_rule: FillRule::NonZero,
        }
    }
}

/// One line of plain text of a [`VectorDoc`]; `(x, y)` is the anchor point on the baseline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VectorText {
    /// Identifier, unique within the document.
    pub id: String,
    /// The characters of the line.
    pub text: String,
    /// X of the anchor point in document px.
    pub x: f32,
    /// Y of the baseline in document px.
    pub y: f32,
    /// Font size in document px.
    #[serde(default = "vector_default_font_size")]
    pub font_size: f32,
    /// Fill paint as a CSS colour, or `none`.
    #[serde(default = "vector_default_text_fill")]
    pub fill: String,
    /// CSS font family list; empty means the renderer's default face.
    #[serde(default)]
    pub font_family: String,
    /// Which point of the line sits on `x`.
    #[serde(default)]
    pub anchor: TextAnchor,
    /// Layer name shown in the layer list; empty means "show the id".
    #[serde(default)]
    pub name: String,
    /// Element opacity in `0.0..=1.0`.
    #[serde(default = "vector_default_opacity")]
    pub opacity: f32,
    /// Hidden elements are neither rendered nor hit-tested.
    #[serde(default = "vector_default_visible")]
    pub visible: bool,
    /// Locked elements are rendered but cannot be picked on the canvas.
    #[serde(default)]
    pub locked: bool,
}

impl Default for VectorText {
    fn default() -> Self {
        Self {
            id: String::new(),
            text: String::new(),
            x: 0.0,
            y: 0.0,
            font_size: vector_default_font_size(),
            fill: vector_default_text_fill(),
            font_family: String::new(),
            anchor: TextAnchor::Start,
            name: String::new(),
            opacity: 1.0,
            visible: true,
            locked: false,
        }
    }
}

/// Coordinate space of a [`VectorGradient`] (SVG `gradientUnits`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GradientUnits {
    /// Coordinates are fractions of the painted shape's bounding box (`0.0..=1.0`).
    #[default]
    ObjectBoundingBox,
    /// Coordinates are in document pixels.
    UserSpaceOnUse,
}

/// One colour stop along a [`VectorGradient`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GradientStop {
    /// Position along the gradient in `0.0..=1.0`.
    pub offset: f32,
    /// CSS colour string (e.g. `#22d3ee`).
    pub color: String,
    /// Stop opacity in `0.0..=1.0`.
    #[serde(default = "vector_default_opacity")]
    pub opacity: f32,
}

/// Geometry of a [`VectorGradient`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum GradientKind {
    Linear {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
    },
    Radial {
        cx: f32,
        cy: f32,
        r: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fx: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fy: Option<f32>,
    },
}

/// Reusable linear or radial gradient stored in [`VectorDoc::gradients`] and referenced as `url(#id)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VectorGradient {
    pub id: String,
    #[serde(flatten)]
    pub kind: GradientKind,
    #[serde(default)]
    pub units: GradientUnits,
    #[serde(default)]
    pub stops: Vec<GradientStop>,
}

/// Embedded raster image or tracing reference layer in a [`VectorDoc`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VectorImage {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default = "vector_default_opacity")]
    pub opacity: f32,
    #[serde(default = "vector_default_visible")]
    pub visible: bool,
    #[serde(default)]
    pub locked: bool,
    /// Reference tracing layers are shown on canvas and in previews, and omitted from clean SVG export by default.
    #[serde(default)]
    pub reference: bool,
    /// Raster MIME type (`image/png`, `image/jpeg`, `image/webp`).
    pub mime: String,
    /// Base64-encoded compressed raster bytes shared across history snapshots.
    pub data_b64: std::sync::Arc<str>,
}

/// A Glifora artboard: `images` sit at the back, then `paths` in order (index 0 at the back), then `texts` on top.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VectorDoc {
    /// Document name, written as the SVG `<title>`.
    pub name: String,
    /// Artboard width in document px.
    pub width: f32,
    /// Artboard height in document px.
    pub height: f32,
    /// Reusable linear and radial gradients referenced by `url(#id)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gradients: Vec<VectorGradient>,
    /// Embedded raster images and tracing reference layers, painted behind paths.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<VectorImage>,
    /// Shapes in paint order, index 0 at the back.
    #[serde(default)]
    pub paths: Vec<VectorPath>,
    /// Text lines, painted above every path.
    #[serde(default)]
    pub texts: Vec<VectorText>,
}

impl Default for VectorDoc {
    fn default() -> Self {
        Self {
            name: "Novo Vetor".into(),
            width: 256.0,
            height: 256.0,
            gradients: Vec::new(),
            images: Vec::new(),
            paths: Vec::new(),
            texts: Vec::new(),
        }
    }
}

impl VectorDoc {
    /// Export a clean standalone SVG string with zero scripts or external references.
    ///
    /// Reference tracing images (`reference == true`) are omitted; use [`Self::to_svg_with_options`]
    /// to include them (for canvas rendering or visual previews).
    pub fn to_svg(&self) -> String {
        self.to_svg_with_options(false)
    }

    /// Export a standalone SVG string, optionally including reference tracing image layers.
    pub fn to_svg_with_options(&self, include_reference: bool) -> String {
        let mut out = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {} {}">"#,
            svg_number(self.width),
            svg_number(self.height)
        );
        if !self.name.is_empty() {
            out.push_str(&format!("<title>{}</title>", escape_xml(&self.name)));
        }
        let valid_grads: std::collections::HashSet<&str> = self
            .gradients
            .iter()
            .filter(|g| is_safe_svg_id(&g.id) && !g.stops.is_empty())
            .map(|g| g.id.as_str())
            .collect();
        if !valid_grads.is_empty() {
            out.push_str("<defs>");
            for g in &self.gradients {
                if !valid_grads.contains(g.id.as_str()) {
                    continue;
                }
                let units = match g.units {
                    GradientUnits::ObjectBoundingBox => "objectBoundingBox",
                    GradientUnits::UserSpaceOnUse => "userSpaceOnUse",
                };
                match g.kind {
                    GradientKind::Linear { x1, y1, x2, y2 } => {
                        out.push_str(&format!(
                            r#"<linearGradient id="{}" gradientUnits="{units}" x1="{}" y1="{}" x2="{}" y2="{}">"#,
                            escape_xml(&g.id),
                            svg_number(x1),
                            svg_number(y1),
                            svg_number(x2),
                            svg_number(y2)
                        ));
                        push_svg_stops(&mut out, &g.stops);
                        out.push_str("</linearGradient>");
                    }
                    GradientKind::Radial { cx, cy, r, fx, fy } => {
                        out.push_str(&format!(
                            r#"<radialGradient id="{}" gradientUnits="{units}" cx="{}" cy="{}" r="{}""#,
                            escape_xml(&g.id),
                            svg_number(cx),
                            svg_number(cy),
                            svg_number(r.max(0.0))
                        ));
                        if let Some(fx) = fx {
                            out.push_str(&format!(r#" fx="{}""#, svg_number(fx)));
                        }
                        if let Some(fy) = fy {
                            out.push_str(&format!(r#" fy="{}""#, svg_number(fy)));
                        }
                        out.push('>');
                        push_svg_stops(&mut out, &g.stops);
                        out.push_str("</radialGradient>");
                    }
                }
            }
            out.push_str("</defs>");
        }
        for img in &self.images {
            if img.reference && !include_reference {
                continue;
            }
            let Some(mime) = safe_raster_mime(&img.mime) else { continue };
            if img.data_b64.is_empty() || !is_clean_base64(&img.data_b64) {
                continue;
            }
            out.push_str("<image");
            if !img.id.is_empty() {
                out.push_str(&format!(r#" id="{}""#, escape_xml(&img.id)));
            }
            out.push_str(&format!(
                r#" x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="none" href="data:{mime};base64,{}""#,
                svg_number(img.x),
                svg_number(img.y),
                svg_number(img.width.max(0.0)),
                svg_number(img.height.max(0.0)),
                img.data_b64
            ));
            if img.reference {
                out.push_str(r#" data-reference="true""#);
            }
            push_svg_common_attrs(&mut out, img.opacity, img.visible, img.locked, &img.name);
            out.push_str("/>");
        }
        for p in &self.paths {
            out.push_str("<path");
            if !p.id.is_empty() {
                out.push_str(&format!(r#" id="{}""#, escape_xml(&p.id)));
            }
            out.push_str(&format!(
                r#" d="{}" fill="{}" stroke="{}" stroke-width="{}""#,
                escape_xml(&p.d),
                escape_xml(svg_paint_for(&p.fill, &valid_grads)),
                escape_xml(svg_paint_for(&p.stroke, &valid_grads)),
                svg_number(p.stroke_width.max(0.0))
            ));
            if p.fill_rule == FillRule::EvenOdd {
                out.push_str(r#" fill-rule="evenodd""#);
            }
            push_svg_common_attrs(&mut out, p.opacity, p.visible, p.locked, &p.name);
            out.push_str("/>");
        }
        for t in &self.texts {
            out.push_str("<text");
            if !t.id.is_empty() {
                out.push_str(&format!(r#" id="{}""#, escape_xml(&t.id)));
            }
            out.push_str(&format!(
                r#" x="{}" y="{}" font-size="{}" fill="{}""#,
                svg_number(t.x),
                svg_number(t.y),
                svg_number(t.font_size.max(0.0)),
                escape_xml(svg_paint_for(&t.fill, &valid_grads))
            ));
            if !t.font_family.trim().is_empty() {
                out.push_str(&format!(r#" font-family="{}""#, escape_xml(t.font_family.trim())));
            }
            match t.anchor {
                TextAnchor::Start => {}
                TextAnchor::Middle => out.push_str(r#" text-anchor="middle""#),
                TextAnchor::End => out.push_str(r#" text-anchor="end""#),
            }
            push_svg_common_attrs(&mut out, t.opacity, t.visible, t.locked, &t.name);
            out.push_str(&format!(r#" xml:space="preserve">{}</text>"#, escape_xml(&t.text)));
        }
        out.push_str("</svg>");
        out
    }
}

fn push_svg_stops(out: &mut String, stops: &[GradientStop]) {
    for s in stops {
        let off = if s.offset.is_finite() { s.offset.clamp(0.0, 1.0) } else { 0.0 };
        let col = svg_paint(&s.color);
        let col = if col == "none" { "#000000" } else { col };
        out.push_str(&format!(r#"<stop offset="{}" stop-color="{}""#, svg_number(off), escape_xml(col)));
        let op = if s.opacity.is_finite() { s.opacity.clamp(0.0, 1.0) } else { 1.0 };
        if op != 1.0 {
            out.push_str(&format!(r#" stop-opacity="{op}""#));
        }
        out.push_str("/>");
    }
}

fn is_safe_svg_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn safe_raster_mime(mime: &str) -> Option<&'static str> {
    match mime.trim().to_ascii_lowercase().as_str() {
        "image/png" => Some("image/png"),
        "image/jpeg" | "image/jpg" => Some("image/jpeg"),
        "image/webp" => Some("image/webp"),
        _ => None,
    }
}

fn is_clean_base64(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'\n' | b'\r'))
}

/// Paint value for a `fill`/`stroke` attribute: allows `url(#id)` ONLY when `id` is a local
/// gradient defined inside this document's `<defs>`. Never emits external URLs.
fn svg_paint_for<'a>(paint: &'a str, valid_grads: &std::collections::HashSet<&str>) -> &'a str {
    let paint = paint.trim();
    if paint.is_empty() {
        return "none";
    }
    if paint.to_ascii_lowercase().contains("url(") {
        if let Some(id) = local_gradient_ref(paint)
            && valid_grads.contains(id)
        {
            return paint;
        }
        return "none";
    }
    paint
}

/// Extracts `id` from `url(#id)` (case-insensitive `url`, optional quotes/spaces) if it is a safe local ID.
pub fn local_gradient_ref(paint: &str) -> Option<&str> {
    let trimmed = paint.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("url(") || !trimmed.ends_with(')') {
        return None;
    }
    let inner = trimmed[4..trimmed.len() - 1].trim().trim_matches(|c| c == '"' || c == '\'');
    let id = inner.strip_prefix('#')?;
    is_safe_svg_id(id).then_some(id)
}

/// Append the attributes shared by every Glifora element: opacity, visibility, lock and layer name.
fn push_svg_common_attrs(out: &mut String, opacity: f32, visible: bool, locked: bool, name: &str) {
    let opacity = if opacity.is_finite() { opacity.clamp(0.0, 1.0) } else { 1.0 };
    if opacity != 1.0 {
        out.push_str(&format!(r#" opacity="{opacity}""#));
    }
    if !visible {
        out.push_str(r#" display="none""#);
    }
    if locked {
        out.push_str(r#" data-locked="true""#);
    }
    if !name.is_empty() {
        out.push_str(&format!(r#" data-name="{}""#, escape_xml(name)));
    }
}

/// Format a number for an SVG attribute; NaN and infinities become `0` so the file stays valid.
fn svg_number(v: f32) -> String {
    if !v.is_finite() || v == 0.0 { "0".into() } else { format!("{v}") }
}

/// Paint value for a `fill`/`stroke` attribute: empty becomes `none` and `url(...)` references
/// are dropped, because the export defines no paint servers and must not point outside the file.
fn svg_paint(paint: &str) -> &str {
    let paint = paint.trim();
    if paint.is_empty() || paint.to_ascii_lowercase().contains("url(") { "none" } else { paint }
}

/// Escape text for an XML attribute value or text node. Tabs and line breaks become character
/// references (so they survive attribute normalisation) and characters XML 1.0 forbids are dropped.
fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\t' => out.push_str("&#9;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\u{0}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {}
            _ => out.push(c),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Ondel Audio — DAW tracks, SFX cues & loudness target
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AudioTrack {
    pub id: String,
    pub name: String,
    pub gain_db: f32,
    pub pan: f32,
    pub muted: bool,
    pub asset_id: Option<String>,
    #[serde(default)]
    pub trim_start_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trim_end_ms: Option<u64>,
    #[serde(default)]
    pub solo: bool,
    #[serde(default)]
    pub eq_low_db: f32,
    #[serde(default)]
    pub eq_high_db: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioDoc {
    /// Audio keyed by track ID, independent of the import location.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub sources: std::collections::BTreeMap<String, EmbeddedRecording>,
    pub name: String,
    pub sample_rate_hz: u32,
    pub target_lufs: f32,
    #[serde(default)]
    pub tracks: Vec<AudioTrack>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EmbeddedRecording {
    #[serde(default)]
    pub frames: u64,
    pub extension: String,
    pub data: std::sync::Arc<str>,
    pub peaks: Vec<f32>,
}

impl Default for AudioDoc {
    fn default() -> Self {
        Self { sources: Default::default(), name: "Nova Sessão".into(), sample_rate_hz: 48_000, target_lufs: -14.0, tracks: Vec::new() }
    }
}

// ---------------------------------------------------------------------------
// Kadrel Motion — cutscene / VFX timeline & captions
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MotionKeyframe {
    pub time_ms: u64,
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
    #[serde(default = "vector_default_opacity")]
    pub scale: f32,
    #[serde(default = "vector_default_opacity")]
    pub opacity: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MotionClip {
    pub id: String,
    pub track: String,
    pub start_ms: u64,
    pub duration_ms: u64,
    pub asset_id: Option<String>,
    pub label: String,
    #[serde(default = "vector_default_opacity")]
    pub opacity: f32,
    #[serde(default)]
    pub trim_in_ms: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keyframes: Vec<MotionKeyframe>,
}

impl Default for MotionClip {
    fn default() -> Self {
        Self {
            id: String::new(),
            track: String::new(),
            start_ms: 0,
            duration_ms: 1000,
            asset_id: None,
            label: String::new(),
            opacity: 1.0,
            trim_in_ms: 0,
            keyframes: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaptionCue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MotionDoc {
    /// Dialogue has no implicit timing. Keep script lines separate from timed cues.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub scripts: std::collections::BTreeMap<String, Vec<DialogueEntry>>,
    pub name: String,
    pub fps: f32,
    #[serde(default)]
    pub clips: Vec<MotionClip>,
    #[serde(default)]
    pub captions: Vec<CaptionCue>,
}

impl Default for MotionDoc {
    fn default() -> Self {
        Self { scripts: Default::default(), name: "Nova Sequência".into(), fps: 30.0, clips: Vec::new(), captions: Vec::new() }
    }
}

impl MotionDoc {
    pub fn duration_ms(&self) -> u64 {
        self.clips.iter().map(|c| c.start_ms.saturating_add(c.duration_ms)).max().unwrap_or(0)
    }
}

// ---------------------------------------------------------------------------
// Skendor Studio — 3D scene graph & Gravora Engine link
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneNode {
    pub id: String,
    pub name: String,
    pub position: [f32; 3],
    pub rotation_deg: [f32; 3],
    pub scale: [f32; 3],
    pub asset_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneCamera {
    pub position: [f32; 3],
    pub target: [f32; 3],
    pub fov_deg: f32,
}

impl Default for SceneCamera {
    fn default() -> Self {
        Self { position: [8.0, 6.0, 10.0], target: [0.0, 0.0, 0.0], fov_deg: 55.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneDoc {
    pub name: String,
    pub timecycle: String,
    #[serde(default)]
    pub camera: SceneCamera,
    #[serde(default)]
    pub nodes: Vec<SceneNode>,
}

impl Default for SceneDoc {
    fn default() -> Self {
        Self { name: "Cena Principal".into(), timecycle: "day".into(), camera: SceneCamera::default(), nodes: Vec::new() }
    }
}
