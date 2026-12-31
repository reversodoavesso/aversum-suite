//! Shared foundation for the **Aversum Creative** branch built on **Aversum Kit**.
//!
//! This crate has zero GUI dependencies so it compiles and tests fast on every
//! platform and can be shared by GPUI desktop apps, headless CLI tools, MCP
//! servers and the **Gravora Engine** bridge.

pub mod audio_math;
pub mod brand;
pub mod bridge;
pub mod color_math;
pub mod dialogue;
pub mod draft;
pub mod formulas;
pub mod geom2d;
pub mod gravora;
pub mod handoff;
pub mod history;
pub mod persistence;
pub mod plan_edit;
pub mod project;
pub mod psd;
pub mod library;
pub mod sheet;
pub mod theme;
pub mod vector_edit;
pub mod view2d;
pub mod xlsx;

pub use audio_math::{db_to_linear, encode_wav_pcm16, equal_power_pan, linear_to_db, peak_db, rms_db, synth_preview_wave, waveform_peaks};
pub use brand::{AppId, AppSpec};
pub use bridge::{
    AudioDoc, AudioTrack, BrushStroke, CaptionCue, CodexDoc, CodexTable, ColorGrade, DialogueEntry,
    FloorplanDoc, FloorplanRoom, FloorplanWall, GradientKind, GradientStop, GradientUnits,
    MotionClip, MotionDoc, MotionKeyframe, Point2, SceneCamera, SceneDoc, SceneNode,
    SurfaceChannels, SurfaceDoc, SurfaceLayer, VectorDoc, VectorGradient, VectorImage, VectorPath,
    VectorText,
};
pub use color_math::{Rgb, apply_grade, contrast_ratio, export_cube_lut, passes_wcag_aa};
pub use formulas::{FormulaError, eval_formula, evaluate_table_row};
pub use geom2d::{PathBuilder, Polygon2, Rect2, Segment2, Vec2, circle_path, export_floorplan_dxf, rect_path, regular_polygon_path, translate_svg_path, wall_to_aabb};
pub use gravora::{
    BuildReport, build_project, compile_audio_bank, compile_codex, compile_cutscene,
    compile_floorplan, compile_scene, compile_surface, export_srt, validate_dialogues,
};
pub use handoff::{ApprovalQueue, ApprovalStatus, HandoffStatus, HandoffStore, HandoffTicket, Proposal, ProposalKind};
pub use history::{Actor, History, HistoryEntry};
pub use persistence::{DocumentStore, RecentProjects};
pub use project::{AssetKind, AssetRecord, AssetStatus, ProjectPaths, SCHEMA_VERSION, StudioManifest, StudioProject, sha2_bytes, sha2_file};
pub use theme::{Accent, AccentTokens, FONT_BODY, FONT_DISPLAY, FONT_MONO, GlassDensity, GlassSpec, ThemeMode};
