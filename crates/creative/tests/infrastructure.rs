use creative::{AssetKind, StudioProject, DocumentStore, SceneDoc, HandoffStore, HandoffStatus, AppId, build_project, library::{Index, resolve}};
use std::{fs, time::Instant};

#[test]
fn stale_manifest_is_rejected_and_invalid_paths_are_not_registered() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = StudioProject::init(dir.path(), "original").unwrap();
    let mut stale = p.clone();
    p.manifest.name = "first".into();
    p.save().unwrap();
    stale.manifest.name = "second".into();
    assert!(stale.save().is_err());
    assert_eq!(StudioProject::open(dir.path()).unwrap().manifest.name, "first");
    for rel in ["../bad", "raw/../bad", "C:/bad", "/bad", "raw//bad"] {
        assert!(resolve(dir.path(), rel).is_err());
        assert!(p.register_asset("bad", "bad", AssetKind::Scene, rel, vec![]).is_err());
    }
}

#[test]
fn reconnect_and_claim_use_stable_id_after_project_move() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("project");
    let mut p = StudioProject::init(&root,"Alpha")?;
    fs::write(root.join("raw/a.svg"), "<svg/>")?;
    p.index_raw()?;
    let id = p.manifest.assets[0].id.clone();
    p.manifest.assets[0].details.favorite = true;
    p.manifest.assets[0].details.collections.push("oak".into());
    p.manifest.assets[0].tags.push("tree".into());
    p.save()?;
    let t = HandoffStore::open(&root).dispatch(AppId::Skendor, AppId::Glifora, Some(id.clone()), "edit", "{}")?;
    let moved = dir.path().join("relocated");
    fs::rename(root, &moved)?;
    let mut p = StudioProject::open(&moved)?;
    fs::rename(moved.join("raw/a.svg"), moved.join("raw/b.svg"))?;
    p.reconnect(&id, "raw/b.svg")?;
    p.save()?;
    let index = Index::new(&p.manifest.assets);
    assert_eq!(index.search("★ TREE oak glifora b.svg").count(), 1);
    let store = HandoffStore::open(&moved);
    assert!(store.claim(&t.id, AppId::Kadrel).is_err());
    let claim = store.claim(&t.id, AppId::Glifora)?;
    assert!(store.claim(&t.id, AppId::Glifora).is_err());
    drop(claim);
    let resumed = store.claim(&t.id, AppId::Glifora)?;
    assert_eq!(resumed.source()?, moved.join("raw/b.svg"));
    resumed.finish(HandoffStatus::Completed)?;
    assert!(store.claim(&t.id, AppId::Glifora).is_err());
    Ok(())
}

#[test]
fn graph_invalidation_and_damaged_source() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut p = StudioProject::init(dir.path(), "project")?;
    let mut scene = SceneDoc::default();
    scene.nodes.push(creative::SceneNode { id: "one".into(), name: "part".into(), position: [0.;3],
        rotation_deg: [0.;3], scale: [1.;3], asset_id: Some("model".into()) });
    let file = dir.path().join("raw/a.scene.json");
    DocumentStore::save_json(&file, &scene)?;
    p.register_asset("scene","scene", AssetKind::Scene, "raw/a.scene.json", vec![])?;
    for key in ["model","texture"] {
        fs::write(dir.path().join("raw").join(key), key)?;
        p.register_asset(key, key, AssetKind::Generic, format!("raw/{key}"), vec![])?;
    }
    p.manifest.assets[1].details.dependencies.push("texture".into());
    assert_eq!(build_project(&mut p).compiled, ["scene"]);
    let mut p = StudioProject::open(dir.path())?;
    assert!(build_project(&mut p).compiled.is_empty());
    scene.name = "revision".to_string();
    DocumentStore::save_json(&file,&scene)?;
    p.register_asset("scene","scene", AssetKind::Scene,"raw/a.scene.json",vec![])?;
    assert_eq!(build_project(&mut p).compiled, ["scene"]);
    assert!(build_project(&mut p).compiled.is_empty());
    let index = Index::new(&p.manifest.assets);
    assert_eq!(index.closure(&p.manifest.assets, "scene")?, [2,1,0]);
    assert_eq!(index.dependents("model"), [0]);
    fs::write(dir.path().join("raw/texture"), "changed")?;
    assert_eq!(build_project(&mut p).compiled, ["scene"]);
    p.manifest.assets[2].details.dependencies.push("scene".into());
    assert!(!build_project(&mut p).errors.is_empty());
    p.manifest.assets[2].details.dependencies.clear();
    fs::write(&file, "{")?;
    assert!(!build_project(&mut p).errors.is_empty());
    assert_eq!(fs::read_to_string(file)?, "{");
    Ok(())
}

#[test]
fn retention_and_read_only_drafts() -> anyhow::Result<()> {
    use creative::draft::DraftFile;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("queue.json");
    let (mut file, _) = DraftFile::open_at::<u32>(path.clone())?;
    file.set_retention(3);
    for n in 0..8 { file.write(&n)?; }
    let (mut file, current) = DraftFile::open_at::<u32>(path.clone())?;
    assert_eq!(current, Some(7));
    assert_eq!(file.timestamps()?.len(), 3);
    assert_eq!(file.previous::<u32>(2)?, 4);
    let original = fs::metadata(&path)?.permissions();
    let mut protected = original.clone();
    protected.set_readonly(true);
    fs::set_permissions(&path, protected)?;
    let outcome = file.write(&9);
    fs::set_permissions(&path, original)?;
    assert!(outcome.is_err());
    assert_eq!(fs::read_to_string(path)?, "7");
    Ok(())
}

#[test]
#[ignore = "explicit scale measurement"]
fn scale() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut p = StudioProject::init(dir.path(), "scale")?;
    for i in 0..3000 { fs::write(dir.path().join(format!("raw/item-{i}.txt")), format!("text {i}"))?; }
    let start = Instant::now();
    assert_eq!(p.index_raw()?,3000);
    p.save()?;
    let scan = start.elapsed();
    let start = Instant::now();
    let p = StudioProject::open(dir.path())?;
    let opened = start.elapsed();
    let start = Instant::now();
    let index = Index::new(&p.manifest.assets);
    let indexed = start.elapsed();
    let start = Instant::now();
    for i in 0..100 { assert_eq!(index.search(&format!("item-{i}.txt")).count(),1); }
    println!("3000 sources scan+save={scan:?}, open={opened:?}, index={indexed:?}, 100 queries={:?}",start.elapsed());
    Ok(())
}

#[test]
fn monitor_move_copy_detach_trash_and_restore() -> anyhow::Result<()> {
    use creative::library::watch_stamp;
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let mut p = StudioProject::init(root, "Tracking")?;
    let before = watch_stamp(root, "raw")?;
    fs::write(root.join("raw/a.xyz"), b"private-format")?;
    assert_ne!(before, watch_stamp(root, "raw")?);
    p.index_raw()?;
    let id = p.manifest.assets[0].id.clone();
    p.create_folder("raw/b")?;
    fs::rename(root.join("raw/a.xyz"),root.join("raw/b/new.xyz"))?;
    assert_eq!(p.index_raw()?,0);
    assert_eq!(p.manifest.assets[0].id, id);
    p.relocate_asset(&id, "raw/renamed.xyz",false)?;
    let copy = p.relocate_asset(&id, "raw/copy.xyz",true)?;
    assert_ne!(copy,id);
    assert!(p.relocate_asset(&id,"raw/copy.xyz",false).is_err());
    p.remove_asset(&copy,false)?;
    assert!(root.join("raw/copy.xyz").exists());
    assert_eq!(p.index_raw()?,0);
    p.remove_asset(&id,true)?;
    assert!(!root.join("raw/renamed.xyz").exists());
    let mut p = StudioProject::open(root)?;
    assert_eq!(p.restore_last_removed()?,id);
    assert_eq!(p.restore_last_removed()?,copy);
    assert_eq!(fs::read(root.join("raw/renamed.xyz"))?,b"private-format");
    Ok(())
}

#[test]
fn model_and_material_references_survive_texture_move() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let mut p = StudioProject::init(root, "linked")?;
    fs::write(root.join("raw/wood.png"), b"source")?;
    fs::write(root.join("raw/mesh.gltf"),br#"{"asset":{"version":"2.0"},"images":[{"uri":"wood.png"}],"meshes":[{}]}"#)?;
    let mut mat = creative::SurfaceDoc::default();
    mat.channels.albedo=Some("raw/wood.png".into());
    DocumentStore::save_json(&root.join("raw/wood.mat.json"),&mat)?;
    p.index_raw()?;
    let id = p.manifest.assets.iter().find(|a| a.source_rel=="raw/wood.png").unwrap().id.clone();
    assert_eq!(Index::new(&p.manifest.assets).dependents(&id).len(),2);
    let report = build_project(&mut p);
    assert!(report.errors.is_empty(),"{:?}",report.errors);
    assert_eq!(report.compiled.len(),1);
    p.relocate_asset(&id,"raw/oak.png",false)?;
    p.index_raw()?;
    assert_eq!(Index::new(&p.manifest.assets).dependents(&id).len(),2);
    let report = build_project(&mut p);
    assert_eq!(report.compiled.len(),1);
    let out: serde_json::Value = DocumentStore::read_optional(&root.join(format!("build/{}.compiled.json",report.compiled[0])))?.unwrap();
    assert_eq!(out["channels"]["albedo"],"raw/oak.png");
    assert!(build_project(&mut p).compiled.is_empty());
    fs::write(root.join("replacement.png"), b"revision")?;
    p.replace_origin(&id,&root.join("replacement.png"))?;
    assert_eq!(fs::read(root.join("raw/oak.png"))?,b"source");
    assert_eq!(Index::new(&p.manifest.assets).dependents(&id).len(),2);
    Ok(())
}

#[test]
fn cancellation_does_not_publish_an_incomplete_scan() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut p = StudioProject::init(dir.path(),"cancel")?;
    fs::write(dir.path().join("raw/file.txt"),"content")?;
    let cancel = std::sync::atomic::AtomicBool::new(true);
    assert!(p.scan(true,&cancel,&Default::default()).is_err());
    assert!(p.manifest.assets.is_empty());
    assert!(StudioProject::open(dir.path())?.manifest.assets.is_empty());
    Ok(())
}

#[test]
fn asset_classification_and_subtypes_cover_suite_domains() {
    use creative::persistence::{classify_asset, classify_subtype};
    let cases = [
        ("raw/scenes/main.scene.json", AssetKind::Scene, "scene"),
        ("raw/scenes/prop.prefab.json", AssetKind::Scene, "prefab"),
        ("raw/meshes/hero.gltf", AssetKind::Scene, "model_3d"),
        ("raw/meshes/rock.lmesh", AssetKind::Scene, "mesh"),
        ("raw/surfaces/brick.mat.json", AssetKind::Material, "material"),
        ("raw/surfaces/grade.cube", AssetKind::Material, "lut"),
        ("raw/textures/wall_albedo.png", AssetKind::Texture, "pbr_map"),
        ("raw/vectors/logo.svg", AssetKind::Vector, "svg"),
        ("raw/vectors/app.ico", AssetKind::Texture, "icon"),
        ("raw/audio/sfx/hit.wav", AssetKind::Audio, "sfx"),
        ("raw/audio/music/theme.flac", AssetKind::Audio, "music"),
        ("raw/motion/intro.mp4", AssetKind::Motion, "video"),
        ("raw/motion/sub.vtt", AssetKind::Motion, "subtitle"),
        ("raw/plans/house.plan.json", AssetKind::Floorplan, "floorplan"),
        ("raw/plans/site.dxf", AssetKind::Floorplan, "cad"),
        ("raw/codex/items.xlsx", AssetKind::Codex, "spreadsheet"),
        ("raw/codex/act1.dialogue.txt", AssetKind::Codex, "dialogue"),
        ("raw/fonts/inter.woff2", AssetKind::Generic, "font"),
        ("raw/scripts/ai.lua", AssetKind::Generic, "script"),
        ("raw/unknown.bin", AssetKind::Generic, "generic"),
    ];
    for (rel, expected_kind, expected_sub) in cases {
        assert_eq!(classify_asset(rel), Some(expected_kind), "kind mismatch for {rel}");
        assert_eq!(classify_subtype(rel), expected_sub, "subtype mismatch for {rel}");
    }
}

#[test]
fn reimport_manual_dependencies_cycle_guard_and_svg_refs() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let mut p = StudioProject::init(root, "deps")?;
    fs::write(root.join("raw/textures/tex.png"), b"v1")?;
    fs::write(
        root.join("raw/vectors/icon.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg"><image href="../textures/tex.png"/><path d="M0 0H1V1Z"/></svg>"#,
    )?;
    fs::write(root.join("raw/scenes/a.scene.json"), r#"{"name":"A","timecycle":"day","nodes":[]}"#)?;
    fs::write(root.join("raw/scenes/b.scene.json"), r#"{"name":"B","timecycle":"day","nodes":[]}"#)?;
    p.index_raw()?;
    let tex_id = p.manifest.assets.iter().find(|a| a.source_rel == "raw/textures/tex.png").unwrap().id.clone();
    let svg = p.manifest.assets.iter().find(|a| a.source_rel == "raw/vectors/icon.svg").unwrap();
    assert_eq!(svg.details.technical["format"], "SVG");
    assert_eq!(svg.details.technical["paths"], 1);
    assert!(svg.details.detected.contains(&tex_id), "svg detected={:?}", svg.details.detected);

    // Manual dependency + cycle guard.
    let a_id = p.manifest.assets.iter().find(|a| a.source_rel == "raw/scenes/a.scene.json").unwrap().id.clone();
    let b_id = p.manifest.assets.iter().find(|a| a.source_rel == "raw/scenes/b.scene.json").unwrap().id.clone();
    p.set_dependency(&a_id, &b_id, true)?;
    assert!(p.set_dependency(&b_id, &a_id, true).is_err(), "cycle must be rejected");
    assert!(p.set_dependency(&a_id, &a_id, true).is_err(), "self-dependency must be rejected");

    // Reimport updates version and observed hash.
    let v_before = p.manifest.assets.iter().find(|a| a.id == tex_id).unwrap().details.version;
    fs::write(root.join("raw/textures/tex.png"), b"v2-longer")?;
    p.reimport_asset(&tex_id)?;
    let tex_after = p.manifest.assets.iter().find(|a| a.id == tex_id).unwrap();
    assert!(tex_after.details.version > v_before);
    assert_eq!(tex_after.details.size, 9);

    // Modified reconnect rejects strict mode and succeeds when explicitly allowed.
    fs::rename(root.join("raw/textures/tex.png"), root.join("raw/textures/tex-edited.png"))?;
    fs::write(root.join("raw/textures/tex-edited.png"), b"v3-modified")?;
    assert!(p.reconnect(&tex_id, "raw/textures/tex-edited.png").is_err());
    p.reconnect_with_policy(&tex_id, "raw/textures/tex-edited.png", true)?;
    assert_eq!(p.manifest.assets.iter().find(|a| a.id == tex_id).unwrap().source_rel, "raw/textures/tex-edited.png");

    // Build emits versioned manifest with outputs, dependencies, and asset_errors.
    let report = build_project(&mut p);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let build_manifest: serde_json::Value = DocumentStore::read_optional(&root.join(".aversum/index/build.json"))?.unwrap();
    assert_eq!(build_manifest["schema"], "aversum.build.v1");
    assert_eq!(build_manifest["project_id"], "deps");
    assert!(build_manifest["outputs"].as_array().unwrap().iter().any(|o| o["id"] == a_id));
    Ok(())
}

#[test]
fn stale_temp_cleanup_preserves_unknown_files() -> anyhow::Result<()> {
    use creative::draft::{TEMP_PREFIX, cleanup_stale_temps};
    let dir = tempfile::tempdir()?;
    let keep = dir.path().join("notes.tmp");
    let fresh = dir.path().join(format!("{TEMP_PREFIX}fresh"));
    fs::write(&keep, b"user-data")?;
    fs::write(&fresh, b"in-flight")?;
    assert_eq!(cleanup_stale_temps(dir.path()), 0);
    assert!(keep.exists());
    assert!(fresh.exists());
    Ok(())
}

#[test]
#[ignore = "explicit real-media stress measurement"]
fn real_media_stress() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let mut p = StudioProject::init(root, "real-media-stress")?;
    let wav = creative::encode_wav_pcm16(48_000, 1, &creative::synth_preview_wave(440, 2400));
    let png_header: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1f\x15c\x89\x00\x00\x00\x0bIDATx\x9cc`\x00\x02\x00\x00\x05\x00\x01\r\n-\xb4\x00\x00\x00\x00IEND\xaeB`\x82";
    for i in 0..100 {
        let color = (i * 12347) % 0xffffff;
        fs::write(root.join(format!("raw/textures/tex-{i:03}.png")), png_header)?;
        fs::write(
            root.join(format!("raw/vectors/vec-{i:03}.svg")),
            format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><image href="../textures/tex-{i:03}.png"/><rect width="32" height="32" fill="#{color:06x}"/></svg>"##),
        )?;
        fs::write(root.join(format!("raw/audio/cue-{i:03}.wav")), &wav)?;
        let mut plan = creative::FloorplanDoc::default();
        plan.title = format!("Plan {i}");
        DocumentStore::save_json(&root.join(format!("raw/plans/plan-{i:03}.plan.json")), &plan)?;
        let mut codex = creative::CodexDoc::new(format!("Codex {i}"));
        codex.add_dialogue(format!("d{i}"), "Hero", format!("Line {i}"), None);
        DocumentStore::save_json(&root.join(format!("raw/codex/codex-{i:03}.codex.json")), &codex)?;
    }
    let t0 = Instant::now();
    let added = p.index_raw()?;
    p.save()?;
    let scan_save = t0.elapsed();
    let t1 = Instant::now();
    let report1 = build_project(&mut p);
    let build1 = t1.elapsed();
    let t2 = Instant::now();
    let report2 = build_project(&mut p);
    let build2 = t2.elapsed();
    println!(
        "500 real mixed-media assets: added={added}, scan+save={scan_save:?}, build1={build1:?} (compiled={}, errors={}), build2={build2:?} (compiled={}, skipped={})",
        report1.compiled.len(), report1.errors.len(), report2.compiled.len(), report2.skipped.len()
    );
    assert!(report1.errors.is_empty(), "{:?}", report1.errors);
    assert!(report2.compiled.is_empty(), "incremental rebuild must skip clean assets");
    Ok(())
}
