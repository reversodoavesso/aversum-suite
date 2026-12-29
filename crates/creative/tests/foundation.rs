use std::fs;

use creative::{
    Actor, AppId, ApprovalQueue, ApprovalStatus, AssetKind, AssetStatus, CodexDoc, FloorplanDoc,
    FloorplanRoom, GlassDensity, HandoffStatus, HandoffStore, History, MotionClip, MotionDoc,
    Point2, Proposal, ProposalKind, SceneDoc, StudioProject, SurfaceDoc, ThemeMode, VectorDoc, VectorPath,
    brand, sha2_bytes,
};

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("aversum-creative-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn brand_specs_and_extension_routing_are_consistent() {
    assert_eq!(AppId::ALL.len(), 8);
    for app in AppId::ALL {
        let s = brand::spec(app);
        assert_eq!(AppId::by_id(app.id()), Some(app));
        assert!(!s.title.is_empty());
        assert!(!s.icon_slug.is_empty());
        assert!(!s.extensions.is_empty());
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let tokens = app.accent().tokens(mode);
            let text = creative::Rgb::from_hex(tokens.text).unwrap();
            let fill = creative::Rgb::from_hex(tokens.subtle).unwrap();
            assert!(creative::passes_wcag_aa(text, fill), "{} {mode:?}", app.id());
        }
    }
    assert_eq!(AppId::for_extension("hero.scene.json"), Some(AppId::Skendor));
    assert_eq!(AppId::for_extension("brick.mat.json"), Some(AppId::Cromel));
    assert_eq!(AppId::for_extension("hud.svg"), Some(AppId::Glifora));
    assert_eq!(AppId::for_extension("rain.ogg"), Some(AppId::Ondel));
    assert_eq!(AppId::for_extension("intro.cut.json"), Some(AppId::Kadrel));
    assert_eq!(AppId::for_extension("harbor.plan.json"), Some(AppId::Plandra));
    assert_eq!(AppId::for_extension("items.codex.json"), Some(AppId::Tablen));
    assert_eq!(AppId::for_extension("mood.muse.json"), Some(AppId::Ignera));
    assert!(GlassDensity::Clear.spec().background_alpha < GlassDensity::Regular.spec().background_alpha);
    assert!(GlassDensity::Regular.spec().background_alpha < GlassDensity::Frosted.spec().background_alpha);
}

#[test]
fn project_manifest_tracks_sha256_lineage_and_dirty_state() {
    let dir = temp_dir("project");
    let mut project = StudioProject::init(&dir, "Harbor Demo").unwrap();
    assert_eq!(project.manifest.id, "harbor-demo");
    assert_eq!(project.manifest.engine, "Gravora Engine");

    let src = dir.join("raw/surfaces/wall.mat.json");
    let out = dir.join("build/wall.mat.bin");
    fs::write(&src, r#"{"name":"wall"}"#).unwrap();
    fs::write(&out, b"compiled-v1").unwrap();

    project
        .register_asset("wall-mat", "Wall Material", AssetKind::Material, "raw/surfaces/wall.mat.json", vec!["pbr".into()])
        .unwrap();
    assert_eq!(project.dirty_count(), 1);
    assert_eq!(project.assets_for(AppId::Cromel).len(), 1);

    project.mark_compiled("wall-mat", "build/wall.mat.bin").unwrap();
    assert_eq!(project.refresh_status(), 0);
    assert_eq!(project.manifest.assets[0].status, AssetStatus::Clean);
    project.save().unwrap();

    // Modify source -> refresh detects Dirty.
    fs::write(&src, r#"{"name":"wall-v2"}"#).unwrap();
    let mut reopened = StudioProject::open(&dir).unwrap();
    assert_eq!(reopened.refresh_status(), 1);
    assert_eq!(reopened.manifest.assets[0].status, AssetStatus::Dirty);
    assert_eq!(sha2_bytes(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");

    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn history_supports_undo_redo_dirty_and_cap() {
    let mut h = History::new(0_i32, 3);
    assert!(!h.is_dirty());
    assert!(!h.push("noop", Actor::Human, 0));
    assert!(h.push("one", Actor::Human, 1));
    assert!(h.is_dirty());
    assert!(h.push("two", Actor::Agent { name: "ignera".into() }, 2));
    assert_eq!(*h.current(), 2);
    assert_eq!(h.undo(), Some(&1));
    assert_eq!(h.redo(), Some(&2));
    h.mark_saved();
    assert!(!h.is_dirty());
    assert!(h.push("three", Actor::Human, 3));
    assert_eq!(h.len(), 3);
    assert_eq!(*h.current(), 3);
    assert!(h.is_dirty());
}

#[test]
fn handoffs_and_approvals_roundtrip_on_disk() {
    let dir = temp_dir("handoff");
    let _ = StudioProject::init(&dir, "Test Studio").unwrap();
    let store = HandoffStore::open(&dir);
    let ticket = store
        .create("t-1", AppId::Skendor, AppId::Cromel, Some("wall-mat".into()), "edit", "{}")
        .unwrap();
    assert_eq!(ticket.status, HandoffStatus::Pending);
    assert_eq!(store.list_for(AppId::Cromel, true).unwrap().len(), 1);
    store.set_status("t-1", HandoffStatus::Completed).unwrap();
    assert_eq!(store.list_for(AppId::Cromel, true).unwrap().len(), 0);
    assert_eq!(store.list_for(AppId::Cromel, false).unwrap().len(), 1);

    let mut queue = ApprovalQueue::load(&dir).unwrap();
    queue
        .submit(Proposal {
            id: "p-1".into(),
            source_app: AppId::Ignera,
            agent_name: "local-sd".into(),
            kind: ProposalKind::Concept,
            target_rel_path: "raw/surfaces/alley.png".into(),
            preview_path: None,
            prompt: "rainy harbor alley".into(),
            status: ApprovalStatus::Pending,
            reviewer_note: String::new(),
            created_unix: 0,
        })
        .unwrap();
    assert_eq!(queue.pending_count(), 1);
    queue.decide("p-1", true, "approved for lookdev").unwrap();
    queue.save(&dir).unwrap();
    let loaded = ApprovalQueue::load(&dir).unwrap();
    assert_eq!(loaded.pending_count(), 0);
    assert_eq!(loaded.proposals[0].status, ApprovalStatus::Approved);

    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn bridge_documents_export_cleanly() {
    let mut codex = CodexDoc::new("Harbor Lore");
    codex.add_table("weapons", vec!["id".into(), "damage".into()]);
    codex.add_dialogue("d01", "Captain", "Fog rolls in early.", None);
    let engine_json = codex.to_engine_json();
    assert_eq!(engine_json["schema"], "gravora.codex.v1");

    let mut plan = FloorplanDoc::default();
    plan.rooms.push(FloorplanRoom { id: "r1".into(), label: "Pier".into(), origin: Point2 { x: 0.0, y: 0.0 }, width_m: 4.0, depth_m: 5.0 });
    assert_eq!(plan.total_area_m2(), 20.0);

    let mut vec_doc = VectorDoc::default();
    vec_doc.paths.push(VectorPath { id: "dot".into(), d: "M0 0h10v10H0z".into(), fill: "#22d3ee".into(), stroke: "none".into(), stroke_width: 0.0, ..Default::default() });
    let svg = vec_doc.to_svg();
    assert!(svg.starts_with("<svg ") && svg.contains("M0 0h10v10H0z") && svg.ends_with("</svg>"));

    let mut motion = MotionDoc::default();
    motion.clips.push(MotionClip { id: "c1".into(), track: "camera".into(), start_ms: 500, duration_ms: 1200, asset_id: None, label: "Pan".into(), ..Default::default() });
    assert_eq!(motion.duration_ms(), 1700);

    let _ = SurfaceDoc::default();
    let _ = SceneDoc::default();
}

#[test]
fn installed_names_and_icons_match_the_editor_switcher() {
    let list = include_str!("../../apps/programs.txt");
    for app in AppId::ALL {
        let rows: Vec<_> = list.lines().map(|line| line.split('|').map(str::trim).collect::<Vec<_>>())
            .filter(|cells| cells.first() == Some(&app.id())).collect();
        assert_eq!(rows.len(), 1, "{}", app.id());
        let row = &rows[0];
        assert_eq!(row[1], format!("{}.exe", app.short_name()));
        assert_eq!(row[2], app.spec().title);
        assert_eq!(row[3], app.icon_slug());
        assert_eq!(row[4], app.spec().title);
    }
}

#[test]
fn initializing_twice_preserves_the_project_and_invalid_documents_stay_in_place() {
    let dir = tempfile::tempdir().unwrap();
    StudioProject::init(dir.path(), "Original").unwrap();
    assert!(StudioProject::init(dir.path(), "Replacement").is_err());
    assert_eq!(StudioProject::open(dir.path()).unwrap().manifest.name, "Original");
    let path = dir.path().join("scene.json");
    let read = || creative::DocumentStore::read_optional::<SceneDoc>(&path);
    assert!(read().unwrap().is_none());
    fs::write(&path, "{").unwrap();
    assert!(read().is_err());
    assert_eq!(fs::read(&path).unwrap(), b"{");
    let scene = SceneDoc { timecycle: "night".into(), ..Default::default() };
    creative::DocumentStore::save_json(&path, &scene).unwrap();
    assert_eq!(read().unwrap(), Some(scene));
}
