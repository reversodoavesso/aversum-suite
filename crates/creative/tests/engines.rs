use std::collections::BTreeMap;
use std::fs;

use creative::{
    AssetKind, AudioDoc, AudioTrack, CaptionCue, CodexDoc, ColorGrade, DocumentStore,
    FloorplanDoc, FloorplanRoom, FloorplanWall, MotionClip, MotionDoc, Point2, Polygon2,
    RecentProjects, Rgb, SceneDoc, SceneNode, Segment2, StudioProject, SurfaceDoc, Vec2,
    apply_grade, build_project, circle_path, compile_audio_bank, compile_floorplan,
    compile_scene, contrast_ratio, db_to_linear, encode_wav_pcm16, equal_power_pan,
    eval_formula, evaluate_table_row, export_cube_lut, export_srt, linear_to_db,
    passes_wcag_aa, peak_db, rect_path, regular_polygon_path, rms_db, synth_preview_wave,
    validate_dialogues, wall_to_aabb, waveform_peaks,
};
use serde_json::json;

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("aversum-engines-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn formula_engine_handles_arithmetic_builtins_and_rows() {
    let mut vars = BTreeMap::new();
    vars.insert("base".into(), 10.0);
    vars.insert("mult".into(), 2.5);
    assert_eq!(eval_formula("=base * mult + 5", &vars).unwrap(), 30.0);
    assert_eq!(eval_formula("SUM(1, 2, 3, 4)", &vars).unwrap(), 10.0);
    assert_eq!(eval_formula("AVG(10, 20, 30)", &vars).unwrap(), 20.0);
    assert_eq!(eval_formula("CLAMP(15, 0, 10)", &vars).unwrap(), 10.0);
    assert_eq!(eval_formula("LERP(0, 100, 0.25)", &vars).unwrap(), 25.0);
    assert_eq!(eval_formula("IF(base > 5, 1, 0)", &vars).unwrap(), 1.0);
    assert!(eval_formula("1 / 0", &vars).is_err());

    let cols = vec!["dmg".into(), "bonus".into(), "total".into()];
    let mut row = BTreeMap::new();
    row.insert("dmg".into(), json!(12));
    row.insert("bonus".into(), json!(3));
    row.insert("total".into(), json!("=dmg + bonus * 2"));
    let computed = evaluate_table_row(&cols, &row);
    assert_eq!(computed.get("total"), Some(&18.0));
}

#[test]
fn geom2d_and_svg_paths_work() {
    let s1 = Segment2::new(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0));
    let s2 = Segment2::new(Vec2::new(0.0, 10.0), Vec2::new(10.0, 0.0));
    let hit = s1.intersect(s2).unwrap();
    assert!((hit.x - 5.0).abs() < 1e-4 && (hit.y - 5.0).abs() < 1e-4);

    let poly = Polygon2::new(vec![
        Vec2::new(0.0, 0.0),
        Vec2::new(4.0, 0.0),
        Vec2::new(4.0, 3.0),
        Vec2::new(0.0, 3.0),
    ]);
    assert!((poly.area() - 12.0).abs() < 1e-4);
    assert!(poly.contains_point(Vec2::new(2.0, 1.5)));
    assert!(!poly.contains_point(Vec2::new(5.0, 1.5)));

    let wall = FloorplanWall {
        id: "w1".into(),
        a: Point2 { x: 0.0, y: 0.0 },
        b: Point2 { x: 4.0, y: 0.0 },
        thickness_m: 0.2,
        height_m: 3.0,
    };
    let (min, max) = wall_to_aabb(&wall);
    assert!((min[0] - 0.0).abs() < 1e-4 && (max[0] - 4.0).abs() < 1e-4);
    assert!((max[1] - 3.0).abs() < 1e-4);

    assert!(rect_path(0.0, 0.0, 10.0, 10.0, 2.0).starts_with("M"));
    assert!(circle_path(5.0, 5.0, 4.0).contains('C'));
    assert!(regular_polygon_path(0.0, 0.0, 10.0, 6).ends_with('Z'));
}

#[test]
fn color_math_checks_contrast_grade_and_cube_lut() {
    let dark = Rgb::from_hex("#0a0a0a").unwrap();
    let light = Rgb::from_hex("#fafafa").unwrap();
    assert!(contrast_ratio(dark, light) > 18.0);
    assert!(passes_wcag_aa(dark, light));
    assert_eq!(dark.to_hex(), "#0a0a0a");

    let graded = apply_grade(Rgb::new(0.5, 0.5, 0.5), &ColorGrade { exposure: 1.0, ..Default::default() });
    assert!(graded.r > 0.5);

    let lut = export_cube_lut("Aversum Neutral", 2, &ColorGrade::default());
    assert!(lut.contains("LUT_3D_SIZE 2"));
    assert!(lut.contains("TITLE \"Aversum Neutral\""));
}

#[test]
fn audio_math_computes_levels_waves_and_wav() {
    assert!((db_to_linear(0.0) - 1.0).abs() < 1e-5);
    assert!((linear_to_db(1.0)).abs() < 1e-5);
    let (l, r) = equal_power_pan(0.0);
    assert!((l * l + r * r - 1.0).abs() < 1e-4);

    let samples = vec![0.0, 0.5, -0.5, 1.0, -1.0, 0.25];
    assert!(peak_db(&samples) > -0.1);
    assert!(rms_db(&samples) < 0.0);
    assert_eq!(waveform_peaks(&samples, 3).len(), 3);
    assert_eq!(synth_preview_wave(7, 32).len(), 32);

    let wav = encode_wav_pcm16(48_000, 1, &samples);
    assert!(wav.starts_with(b"RIFF") && &wav[8..12] == b"WAVE");
    assert_eq!(wav.len(), 44 + samples.len() * 2);
}

#[test]
fn gravora_compilers_and_batch_build_work() {
    let dir = temp_dir("build");
    let mut project = StudioProject::init(&dir, "Harbor").unwrap();

    let mut scene = SceneDoc::default();
    scene.nodes.push(SceneNode {
        id: "n1".into(),
        name: "Beacon".into(),
        position: [1.0, 2.0, 3.0],
        rotation_deg: [0.0; 3],
        scale: [1.0; 3],
        asset_id: None,
    });
    assert_eq!(compile_scene(&scene, Some(&project))["formato"], "auriga-scene");

    let mut codex = CodexDoc::new("Story");
    codex.add_dialogue("d1", "NPC", "Hello", Some("missing".into()));
    assert_eq!(validate_dialogues(&codex).len(), 1);

    let mut plan = FloorplanDoc::default();
    plan.rooms.push(FloorplanRoom { id: "r1".into(), label: "Dock".into(), origin: Point2 { x: 0.0, y: 0.0 }, width_m: 4.0, depth_m: 6.0 });
    assert_eq!(compile_floorplan(&plan)["total_area_m2"], 24.0);

    let mut audio = AudioDoc::default();
    audio.tracks.push(AudioTrack { id: "t1".into(), name: "Wind".into(), gain_db: -6.0, pan: 0.0, muted: false, asset_id: None, ..Default::default() });
    assert_eq!(compile_audio_bank(&audio)["schema"], "gravora.audio_bank.v1");

    let mut motion = MotionDoc::default();
    motion.clips.push(MotionClip { id: "c1".into(), track: "cam".into(), start_ms: 0, duration_ms: 1000, asset_id: None, label: "Open".into(), ..Default::default() });
    motion.captions.push(CaptionCue { start_ms: 100, end_ms: 1500, text: "Amanhecer".into() });
    let srt = export_srt(&motion);
    assert!(srt.contains("00:00:00,100 --> 00:00:01,500"));

    // Save raw docs and test discovery + batch build.
    DocumentStore::save_json(&dir.join("raw/scenes/main.scene.json"), &scene).unwrap();
    DocumentStore::save_json(&dir.join("raw/surfaces/brick.mat.json"), &SurfaceDoc { name: "Brick".into(), ..Default::default() }).unwrap();
    let discovered = DocumentStore::discover_unregistered(&project);
    assert_eq!(discovered.len(), 2);

    project.register_asset("main-scene", "Main Scene", AssetKind::Scene, "raw/scenes/main.scene.json", vec![]).unwrap();
    project.register_asset("brick-mat", "Brick", AssetKind::Material, "raw/surfaces/brick.mat.json", vec![]).unwrap();
    let report = build_project(&mut project);
    assert_eq!(report.compiled.len(), 2);
    assert!(report.errors.is_empty());

    let mut recent = RecentProjects::default();
    recent.push("a", 2);
    recent.push("b", 2);
    recent.push("a", 2);
    assert_eq!(recent.paths, vec!["a", "b"]);

    fs::remove_dir_all(&dir).unwrap();
}
