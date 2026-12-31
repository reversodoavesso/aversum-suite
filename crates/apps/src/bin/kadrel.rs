//! Kadrel Motion: video editing, cutscenes, VFX timeline and captions.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

use apps::creative::{
    Header, denorm01, norm01, recovery::{Draft, DraftApp}, property_row,
    workspace_shell_full, DocApp, DocFiles, DocSession, Format,
};
use creative::{
    Actor, AppId, CaptionCue, History, MotionClip, MotionDoc, MotionKeyframe, StudioProject,
    compile_cutscene, export_srt,
};
use gpui::{AppContext as _, InteractiveElement, StatefulInteractiveElement, StyledImage as _, relative};
use kit::Stepper;
use kit::tokens::typography;
use std::sync::Arc;
use std::time::Duration;
use suite::prelude::*;

const FPS_PRESETS: [f32; 3] = [24.0, 30.0, 60.0];

acts! {
    OpenProject { path: String },
    GetDoc,
    RenderPreview {
        #[serde(default)]
        time_ms: Option<u64>,
        #[serde(default)]
        max_size: Option<u32>,
        #[serde(default)]
        region: Option<apps::mcp_image::CropRegion>,
        #[serde(default)]
        grid: Option<bool>,
    },
    AddClip { track: String, start_ms: u64, duration_ms: u64, label: String },
    UpdateClip {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        track: Option<String>,
        #[serde(default)]
        start_ms: Option<u64>,
        #[serde(default)]
        duration_ms: Option<u64>,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        opacity: Option<f32>,
        #[serde(default)]
        trim_in_ms: Option<u64>,
    },
    RemoveClip {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
    },
    SplitClip {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        at_ms: Option<u64>,
    },
    SetKeyframe {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
        time_ms: u64,
        #[serde(default)]
        x: Option<f32>,
        #[serde(default)]
        y: Option<f32>,
        #[serde(default)]
        scale: Option<f32>,
        #[serde(default)]
        opacity: Option<f32>,
    },
    RemoveKeyframe {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
        time_ms: u64,
    },
    SelectClip { index: usize },
    AddCaption { start_ms: u64, end_ms: u64, text: String },
    UpdateCaption {
        index: usize,
        #[serde(default)]
        start_ms: Option<u64>,
        #[serde(default)]
        end_ms: Option<u64>,
        #[serde(default)]
        text: Option<String>,
    },
    RemoveCaption { index: usize },
    Seek { ms: u64 },
    SetFps { fps: f32 },
    Batch {
        ops: Vec<serde_json::Value>,
        #[serde(default)]
        preview: Option<bool>,
    },
    ExportSrt,
    ExportCutscene,
    Undo,
    Redo,
}

struct KadrelApp {
    recovery: Draft,
    project: Option<StudioProject>,
    files: DocFiles<MotionDoc>,
    selected_clip: Option<usize>,
    playhead_ms: u64,
    preview: Option<Arc<gpui::RenderImage>>,
    preview_key: Option<(u64, u64)>,
    playing: bool,
    play_task: Option<gpui::Task<()>>,
}

impl EventEmitter<Note> for KadrelApp {}

#[path = "kadrel/ops.rs"]
mod ops;
#[path = "kadrel/subtitles.rs"]
mod subtitles;
#[path = "kadrel/render.rs"]
mod render;

impl DocApp for KadrelApp {
    type Doc = MotionDoc;
    const APP: AppId = AppId::Kadrel;

    const FORMATS: &'static [Format<Self::Doc>] = &[
        Format::json(m!("Documento"), "motion.json"),
        Format::new(m!("Legenda"), "srt", |doc| subtitles::encode(doc, false), |data| subtitles::decode(data, false)),
        Format::export(m!("Exportar cutscene"), "cutscene.json", |doc| Ok(serde_json::to_vec_pretty(&compile_cutscene(doc))?)),
        Format::new(m!("Legenda"), "vtt", |doc| subtitles::encode(doc, true), |data| subtitles::decode(data, true)),
        Format::export(m!("Exportar GIF"), "gif", |doc| render::encode_gif(doc, None)),
        Format::export(m!("Exportar MP4"), "mp4", |doc| render::encode_mp4(doc, None)),
        Format::export(m!("Imagem"), "png", |doc| render::encode_frame_png(doc, None, 0)),
    ];

    fn validate(doc: &Self::Doc) -> anyhow::Result<()> {
        anyhow::ensure!(doc.fps.is_finite() && doc.fps > 0.0, "{}", t!("Formato inválido."));
        for c in &doc.captions {
            anyhow::ensure!(c.end_ms > c.start_ms, "{}", t!("Formato de legenda inválido."));
        }
        Ok(())
    }
    fn dependencies(doc: &Self::Doc) -> Vec<String> {
        let mut out: Vec<String> = doc.clips.iter().filter_map(|c| c.asset_id.clone())
            .chain(doc.scripts.keys().cloned()).collect();
        out.sort();
        out.dedup();
        out
    }
    fn doc_open_history(&mut self, cx: &mut Context<Self>) { self.open_history_view(cx); }
    fn doc_recover_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.recover_latest_draft(window, cx); }
    fn doc_flush_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.checkpoint_now(window, cx); }

    fn reference(doc: &mut MotionDoc, id: &str, path: &std::path::Path) -> anyhow::Result<()> {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        if name.ends_with(".codex.json") {
            let data = std::fs::read(path)?;
            let codex: creative::CodexDoc = serde_json::from_slice(&data)?;
            anyhow::ensure!(!codex.dialogues.is_empty(), "{}", t!("Arquivo vazio."));
            doc.scripts.insert(id.to_owned(), codex.dialogues);
        } else if name.ends_with(".srt") || name.ends_with(".vtt") {
            let data = std::fs::read(path)?;
            let cues = subtitles::decode(&data, name.ends_with(".vtt"))?;
            for cue in cues.captions {
                if !doc.captions.contains(&cue) { doc.captions.push(cue); }
            }
        } else if [".wav", ".flac", ".mp3", ".ogg"].iter().any(|ext| name.ends_with(ext)) {
            let mut reader = rf_convert::audio::AudioReader::open(path)?;
            let channels = usize::from(reader.channels).max(1);
            let mut frames: u64 = 0;
            while let Some(block) = reader.next_block()? {
                frames = frames.saturating_add((block.len() / channels) as u64);
            }
            let duration_ms = frames.saturating_mul(1000).checked_div(u64::from(reader.sample_rate)).unwrap_or(0).max(1);
            let key = format!("audio-{id}");
            if !doc.clips.iter().any(|c| c.id == key) {
                let label = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                doc.clips.push(MotionClip { id: key, label, track: "audio".into(), start_ms: 0, duration_ms, asset_id: Some(id.to_owned()), ..Default::default() });
            }
        } else if [".mp4", ".mkv", ".webm", ".mov"].iter().any(|ext| name.ends_with(ext)) {
            let video = rf_player::open(path)?;
            let duration_ms = (video.duration() * 1000.0).round().max(1.0) as u64;
            let key = format!("video-{id}");
            if !doc.clips.iter().any(|c| c.id == key) {
                let label = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                doc.clips.push(MotionClip { id: key, label, track: "video".into(), start_ms: 0, duration_ms, asset_id: Some(id.to_owned()), ..Default::default() });
            }
        } else {
            let data = std::fs::read(path)?;
            let audio: creative::AudioDoc = serde_json::from_slice(&data)?;
            let mut added = false;
            for tr in &audio.tracks {
                let Some(src) = audio.sources.get(&tr.id) else { continue };
                let duration_ms = src.frames.saturating_mul(1000).checked_div(audio.sample_rate_hz as u64).unwrap_or(0);
                if duration_ms == 0 { continue; }
                let key = format!("{id}-{}", tr.id);
                if !doc.clips.iter().any(|clip| clip.id == key) {
                    doc.clips.push(MotionClip { id: key, label: tr.name.clone(), track: tr.id.clone(),
                        start_ms: 0, duration_ms, asset_id: Some(id.to_owned()), ..Default::default() });
                }
                added = true;
            }
            anyhow::ensure!(added, "{}", t!("A faixa não possui áudio incorporado."));
        }
        Ok(())
    }

    fn doc_files(&mut self) -> &mut DocFiles<Self::Doc> { &mut self.files }
    fn blank(&mut self) -> Self::Doc { Self::Doc::default() }

    fn doc_replaced(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_view();
        self.checkpoint(window, cx);
    }
}

impl DraftApp for KadrelApp {
    fn draft(&mut self) -> (&mut Draft, &mut History<Self::Doc>) {
        (&mut self.recovery, self.files.history_mut())
    }

    fn restored(&mut self, project: Option<StudioProject>, doc: Option<Self::Doc>) {
        self.project = project;
        self.files.replace(doc.unwrap_or_default(), None);
        self.refresh_view();
    }

    fn refresh_view(&mut self) {
        self.selected_clip = None;
        self.playhead_ms = 0;
        self.playing = false;
        self.play_task = None;
        self.preview = None;
        self.preview_key = None;
    }
}

impl KadrelApp {
    fn toggle_play(&mut self, cx: &mut Context<Self>) {
        if self.playing {
            self.playing = false;
            self.play_task = None;
            cx.notify();
            return;
        }
        let total_ms = self.files.committed().duration_ms();
        if total_ms == 0 {
            return;
        }
        if self.playhead_ms >= total_ms {
            self.playhead_ms = 0;
        }
        self.playing = true;
        self.play_task = Some(cx.spawn(async move |this, cx| loop {
            let step_ms = this
                .read_with(cx, |this, _| {
                    let fps = this.files.committed().fps.clamp(1.0, 240.0);
                    ((1000.0 / fps).round() as u64).max(16)
                })
                .unwrap_or(33);
            cx.background_executor().timer(Duration::from_millis(step_ms)).await;
            let keep_going = this
                .update(cx, |this, cx| {
                    if !this.playing {
                        return false;
                    }
                    let total = this.files.committed().duration_ms();
                    if total == 0 {
                        this.playing = false;
                        this.play_task = None;
                        cx.notify();
                        return false;
                    }
                    let next = this.playhead_ms.saturating_add(step_ms);
                    if next >= total {
                        this.playhead_ms = total;
                        this.playing = false;
                        this.play_task = None;
                        cx.notify();
                        return false;
                    }
                    this.playhead_ms = next;
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !keep_going {
                break;
            }
        }));
        cx.notify();
    }

    fn split_selected_clip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.selected_clip else { return };
        let mut next = self.files.committed().clone();
        let Some(clip) = next.clips.get(index).cloned() else { return };
        let end_ms = clip.start_ms.saturating_add(clip.duration_ms);
        if self.playhead_ms <= clip.start_ms || self.playhead_ms >= end_ms {
            return;
        }
        let local_ms = self.playhead_ms - clip.start_ms;
        let rem_ms = clip.duration_ms - local_ms;
        let mid_transform = if clip.keyframes.is_empty() {
            None
        } else {
            Some(render::eval_clip_transform(&clip, local_ms))
        };

        let mut left_kfs: Vec<MotionKeyframe> = clip
            .keyframes
            .iter()
            .filter(|k| k.time_ms <= local_ms)
            .cloned()
            .collect();
        let mut right_kfs: Vec<MotionKeyframe> = clip
            .keyframes
            .iter()
            .filter(|k| k.time_ms > local_ms)
            .map(|k| MotionKeyframe {
                time_ms: k.time_ms - local_ms,
                ..k.clone()
            })
            .collect();
        if let Some((x, y, scale, opacity)) = mid_transform {
            if !left_kfs.iter().any(|k| k.time_ms == local_ms) {
                left_kfs.push(MotionKeyframe { time_ms: local_ms, x, y, scale, opacity });
            }
            if !right_kfs.iter().any(|k| k.time_ms == 0) {
                right_kfs.insert(0, MotionKeyframe { time_ms: 0, x, y, scale, opacity });
            }
        }

        let right_clip = MotionClip {
            id: format!("clip-{}", next.clips.len() + 1),
            track: clip.track.clone(),
            start_ms: self.playhead_ms,
            duration_ms: rem_ms,
            asset_id: clip.asset_id.clone(),
            label: format!("{} (2)", clip.label),
            opacity: clip.opacity,
            trim_in_ms: clip.trim_in_ms.saturating_add(local_ms),
            keyframes: right_kfs,
        };
        if let Some(left_clip) = next.clips.get_mut(index) {
            left_clip.duration_ms = local_ms;
            left_clip.keyframes = left_kfs;
        }
        next.clips.insert(index + 1, right_clip);
        self.selected_clip = Some(index + 1);
        self.files.history_mut().push("split-clip", Actor::Human, next);
        self.checkpoint(window, cx);
        cx.notify();
    }

    fn delete_selected_clip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.selected_clip else { return };
        let mut next = self.files.committed().clone();
        if index >= next.clips.len() {
            return;
        }
        next.clips.remove(index);
        self.selected_clip = if next.clips.is_empty() {
            None
        } else {
            Some(index.min(next.clips.len() - 1))
        };
        self.playhead_ms = self.playhead_ms.min(next.duration_ms());
        self.files.history_mut().push("delete-clip", Actor::Human, next);
        self.checkpoint(window, cx);
        cx.notify();
    }

    fn toggle_keyframe_at_playhead(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.selected_clip else { return };
        let mut next = self.files.committed().clone();
        let Some(clip) = next.clips.get_mut(index) else { return };
        let local_ms = self.playhead_ms.saturating_sub(clip.start_ms).min(clip.duration_ms);
        if let Some(pos) = clip.keyframes.iter().position(|k| k.time_ms == local_ms) {
            clip.keyframes.remove(pos);
        } else {
            let (x, y, scale, opacity) = render::eval_clip_transform(clip, local_ms);
            clip.keyframes.push(MotionKeyframe { time_ms: local_ms, x, y, scale, opacity });
            clip.keyframes.sort_by_key(|k| k.time_ms);
        }
        self.files.history_mut().push("toggle-keyframe", Actor::Human, next);
        self.checkpoint(window, cx);
        cx.notify();
    }

    fn set_keyframe_field(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut MotionKeyframe),
    ) {
        let Some(index) = self.selected_clip else { return };
        let mut next = self.files.committed().clone();
        let Some(clip) = next.clips.get_mut(index) else { return };
        let local_ms = self.playhead_ms.saturating_sub(clip.start_ms).min(clip.duration_ms);
        let kf = if let Some(pos) = clip.keyframes.iter().position(|k| k.time_ms == local_ms) {
            &mut clip.keyframes[pos]
        } else {
            let (x, y, scale, opacity) = render::eval_clip_transform(clip, local_ms);
            clip.keyframes.push(MotionKeyframe { time_ms: local_ms, x, y, scale, opacity });
            clip.keyframes.last_mut().expect("just pushed")
        };
        update(kf);
        clip.keyframes.sort_by_key(|k| k.time_ms);
        self.files.history_mut().push("edit-keyframe", Actor::Human, next);
        self.checkpoint(window, cx);
        cx.notify();
    }
}

impl Part for KadrelApp {
    type Act = Act;
    const INFO: Info = Info::app("kadrel", "Kadrel Motion", IconName::Film, Group::Apps, 1220., 760.)
        .commands(&[
            Command::reaches("open-project", "Opens a studio.json project folder", m!("Abre uma pasta de projeto studio.json.")).with(r#"{"path":"C:/games/demo"}"#),
            Command::read("get-doc", "Returns timeline fps, duration, playhead, clips, keyframes and captions").private(),
            Command::read("render-preview", "Renders the frame at time_ms (or current playhead) as an in-memory PNG image").with(r#"{"time_ms":500,"max_size":768}"#).private(),
            Command::change("add-clip", "Adds a clip to the timeline").with(r#"{"track":"camera","start_ms":0,"duration_ms":2000,"label":"Intro"}"#),
            Command::change("update-clip", "Updates a clip's track, timing, label, opacity or trim in-place").with(r#"{"index":0,"duration_ms":3000,"opacity":0.9}"#),
            Command::change("remove-clip", "Removes a clip by index or id (undoable)").with(r#"{"index":0}"#),
            Command::change("split-clip", "Splits a clip at at_ms (or current playhead)").with(r#"{"index":0,"at_ms":1000}"#),
            Command::change("set-keyframe", "Creates or updates a transform keyframe on a clip").with(r#"{"index":0,"time_ms":500,"x":40.0,"y":0.0,"scale":1.2,"opacity":1.0}"#),
            Command::change("remove-keyframe", "Removes a keyframe at time_ms from a clip").with(r#"{"index":0,"time_ms":500}"#),
            Command::read("select-clip", "Selects a timeline clip by index").with(r#"{"index":0}"#),
            Command::change("add-caption", "Adds a timed caption cue").with(r#"{"start_ms":0,"end_ms":1500,"text":"Amanhecer"}"#),
            Command::change("update-caption", "Updates a caption cue's timing or text").with(r#"{"index":0,"text":"Novo texto"}"#),
            Command::change("remove-caption", "Removes a caption cue by index (undoable)").with(r#"{"index":0}"#),
            Command::read("seek", "Moves the playhead in milliseconds").with(r#"{"ms":500}"#),
            Command::change("set-fps", "Sets sequence frame rate").with(r#"{"fps":30.0}"#),
            Command::change("batch", "Atomically applies multiple timeline ops in one undo step").with(r#"{"ops":[{"op":"add-clip","track":"camera","start_ms":0,"duration_ms":2000,"label":"Intro"}],"preview":true}"#).private(),
            Command::read("export-srt", "Exports captions as SubRip (.srt)").private(),
            Command::read("export-cutscene", "Exports cutscene JSON for Gravora Engine").private(),
            Command::change("undo", "Undoes the last edit"),
            Command::change("redo", "Redoes the last undone edit"),
        ])
        .built();

    fn new(_: &mut Window, _: &mut Context<Self>) -> Self {
        Self {
            recovery: Draft::default(),
            project: None,
            files: DocFiles::of(DocSession::with_depth(MotionDoc::default(), 63)),
            selected_clip: None,
            playhead_ms: 0,
            preview: None,
            preview_key: None,
            playing: false,
            play_task: None,
        }
    }

    fn begin(&mut self, args: Vec<std::ffi::OsString>, _: &mut Window, cx: &mut Context<Self>) {
        self.start_draft(args, cx);
    }

    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.leave_draft(window, cx)
    }

    fn title(&self, _: &gpui::App) -> SharedString { self.files.title(Self::INFO.title()) }

    fn background_read(&self, act: Act) -> Option<Box<dyn FnOnce() -> Outcome + Send>> {
        let Act::RenderPreview { time_ms, max_size, region, grid } = act else { return None };
        if !self.recovery.ready() { return None; }
        let doc = self.files.committed().clone();
        let root = self.project.as_ref().map(|p| p.root.clone());
        let time = self.playhead_ms;
        let args = ops::PreviewArgs { time_ms, max_size, region, grid };
        Some(Box::new(move || ops::render_preview_value(&doc, root.as_deref(), time, &args).map_err(Refusal::Failed)))
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        if !self.recovery.ready() && !matches!(&act, Act::OpenProject { .. }) { return Err(Refusal::Failed(t!("Abrindo").into())); }
        match act {
            Act::OpenProject { path } => return self.restore(Some(path.into()), cx),
            Act::GetDoc => return Ok(ops::doc_summary(self.files.committed(), self.playhead_ms, self.selected_clip)),
            Act::RenderPreview { .. } => return Err(Refusal::Failed("preview requires a background request".into())),
            Act::AddClip { track, start_ms, duration_ms, label } => {
                let mut next = self.files.committed().clone();
                let id = format!("clip-{}", next.clips.len() + 1);
                next.clips.push(MotionClip { id, track, start_ms, duration_ms, asset_id: None, label, ..Default::default() });
                self.selected_clip = Some(next.clips.len() - 1);
                self.files.history_mut().push("add-clip", Actor::Human, next);
            }
            Act::UpdateClip { index, id, track, start_ms, duration_ms, label, opacity, trim_in_ms } => {
                let mut next = self.files.committed().clone();
                let ci = ops::resolve_clip(&next, index, id.as_deref()).map_err(Refusal::Wrong)?;
                let c = &mut next.clips[ci];
                if let Some(v) = track { c.track = v; }
                if let Some(v) = start_ms { c.start_ms = v; }
                if let Some(v) = duration_ms { c.duration_ms = v.max(1); }
                if let Some(v) = label { c.label = v; }
                if let Some(v) = opacity { c.opacity = v.clamp(0.0, 1.0); }
                if let Some(v) = trim_in_ms { c.trim_in_ms = v; }
                self.selected_clip = Some(ci);
                self.files.history_mut().push("update-clip", Actor::Human, next);
            }
            Act::RemoveClip { index, id } => {
                let mut next = self.files.committed().clone();
                let ci = ops::resolve_clip(&next, index, id.as_deref()).map_err(Refusal::Wrong)?;
                next.clips.remove(ci);
                self.selected_clip = (!next.clips.is_empty()).then(|| ci.min(next.clips.len() - 1));
                self.playhead_ms = self.playhead_ms.min(next.duration_ms());
                self.files.history_mut().push("remove-clip", Actor::Human, next);
            }
            Act::SplitClip { index, id, at_ms } => {
                let mut next = self.files.committed().clone();
                let ci = ops::resolve_clip(&next, index, id.as_deref()).map_err(Refusal::Wrong)?;
                let right = ops::split_clip_at(&mut next, ci, at_ms.unwrap_or(self.playhead_ms))
                    .map_err(Refusal::Wrong)?;
                self.selected_clip = Some(right);
                self.files.history_mut().push("split-clip", Actor::Human, next);
            }
            Act::SetKeyframe { index, id, time_ms, x, y, scale, opacity } => {
                let mut next = self.files.committed().clone();
                let ci = ops::resolve_clip(&next, index, id.as_deref()).map_err(Refusal::Wrong)?;
                ops::apply_set_keyframe(&mut next, ci, time_ms, x, y, scale, opacity).map_err(Refusal::Wrong)?;
                self.selected_clip = Some(ci);
                self.files.history_mut().push("set-keyframe", Actor::Human, next);
            }
            Act::RemoveKeyframe { index, id, time_ms } => {
                let mut next = self.files.committed().clone();
                let ci = ops::resolve_clip(&next, index, id.as_deref()).map_err(Refusal::Wrong)?;
                next.clips[ci].keyframes.retain(|k| k.time_ms != time_ms);
                self.files.history_mut().push("remove-keyframe", Actor::Human, next);
            }
            Act::SelectClip { index } => {
                if index < self.files.committed().clips.len() {
                    self.selected_clip = Some(index);
                }
            }
            Act::AddCaption { start_ms, end_ms, text } => {
                if end_ms <= start_ms {
                    return Err(Refusal::Wrong("caption end_ms must exceed start_ms".into()));
                }
                let mut next = self.files.committed().clone();
                next.captions.push(CaptionCue { start_ms, end_ms, text });
                self.files.history_mut().push("add-caption", Actor::Human, next);
            }
            Act::UpdateCaption { index, start_ms, end_ms, text } => {
                let mut next = self.files.committed().clone();
                let cap = next.captions.get_mut(index).ok_or_else(|| Refusal::Wrong("caption index out of range".into()))?;
                let s = start_ms.unwrap_or(cap.start_ms);
                let e = end_ms.unwrap_or(cap.end_ms);
                if e <= s {
                    return Err(Refusal::Wrong("caption end_ms must exceed start_ms".into()));
                }
                cap.start_ms = s;
                cap.end_ms = e;
                if let Some(txt) = text { cap.text = txt; }
                self.files.history_mut().push("update-caption", Actor::Human, next);
            }
            Act::RemoveCaption { index } => {
                let mut next = self.files.committed().clone();
                if index >= next.captions.len() {
                    return Err(Refusal::Wrong("caption index out of range".into()));
                }
                next.captions.remove(index);
                self.files.history_mut().push("remove-caption", Actor::Human, next);
            }
            Act::Seek { ms } => {
                self.playhead_ms = ms.min(self.files.committed().duration_ms());
            }
            Act::SetFps { fps } => {
                let mut next = self.files.committed().clone();
                next.fps = fps.clamp(1.0, 240.0);
                self.files.history_mut().push("set-fps", Actor::Human, next);
            }
            Act::Batch { ops: steps, preview } => {
                let (next, sel) = ops::run_atomic_batch(self.files.committed(), self.playhead_ms, self.selected_clip, &steps)
                    .map_err(|e| Refusal::Wrong(format!("batch not applied: {e}")))?;
                let changed = next != *self.files.committed();
                let reply = apps::mcp_image::batch_reply(steps.len(), changed, preview, || {
                    ops::render_preview_value(
                        &next,
                        self.project.as_ref().map(|p| p.root.as_path()),
                        self.playhead_ms.min(next.duration_ms()),
                        &ops::PreviewArgs::default(),
                    )
                }).map_err(Refusal::Failed)?;
                if changed {
                    self.selected_clip = sel;
                    self.playhead_ms = self.playhead_ms.min(next.duration_ms());
                    self.files.history_mut().push("batch", Actor::Human, next);
                    self.checkpoint(window, cx);
                }
                return Ok(reply);
            }
            Act::ExportSrt => {
                return Ok(serde_json::json!({ "srt": export_srt(self.files.committed()) }));
            }
            Act::ExportCutscene => {
                return Ok(compile_cutscene(self.files.committed()));
            }
            Act::Undo => { let _ = self.files.undo(); }
            Act::Redo => { let _ = self.files.redo(); }
        }
        self.checkpoint(window, cx);
        done()
    }
}

impl Render for KadrelApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(state) = self.recovery.opening(cx) { return state; }
        let header = Header::new(AppId::Kadrel)
            .files(&self.files)
            .project(self.project.as_ref().map(|p| p.manifest.name.clone()))
            .pending(self.project.as_ref().map_or(0, StudioProject::dirty_count))
            .history(self.files.can_undo(), self.files.can_redo())
            .on_undo(press(cx, Act::Undo))
            .on_redo(press(cx, Act::Redo))
            .render(cx);
        let header = self.version_header(header, cx);
        let doc = self.files.committed().clone();
        let total_ms = doc.duration_ms().max(1);
        let stamp = self.files.stamp();
        let ph = self.playhead_ms;
        if self.preview_key != Some((stamp, ph)) {
            self.preview_key = Some((stamp, ph));
            let source = doc.clone();
            let project_root = self.project.as_ref().map(|p| p.root.clone());
            let task = cx.background_spawn(async move {
                render::render_frame(
                    &source,
                    project_root.as_deref(),
                    ph,
                    render::PREVIEW_WIDTH,
                    render::PREVIEW_HEIGHT,
                )
                .map(apps::picture::to_screen)
            });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |this, cx| {
                    if this.preview_key != Some((stamp, ph)) {
                        return;
                    }
                    match result {
                        Ok(img) => this.preview = Some(img),
                        Err(e) => cx.emit(Note::Refused(Refusal::Failed(format!("{e:#}")))),
                    }
                    cx.notify();
                });
            })
            .detach();
        }

        let left = v_flex()
            .p(space::SM)
            .gap(space::XS)
            .child(section_label(t!("Clipes"), cx))
            .children(doc.clips.iter().enumerate().map(|(i, c)| {
                ListRow::new(("cl", i), c.label.clone())
                    .subtitle(format!("{} ms · {}", c.duration_ms, c.track))
                    .selected(self.selected_clip == Some(i))
                    .on_click(press(cx, Act::SelectClip { index: i }))
            }))
            .children(doc.scripts.values().flatten().map(|line| format!("{} · {}", line.speaker, line.line)))
            .child(section_label(t!("Legendas"), cx))
            .children(doc.captions.iter().enumerate().map(|(i, cap)| {
                ListRow::new(("cap", i), cap.text.clone()).subtitle(format!("{}–{} ms", cap.start_ms, cap.end_ms))
            }))
            .into_any_element();

        let p = kit::Palette::get(cx);
        let active_caption = doc.captions.iter().find(|c| self.playhead_ms >= c.start_ms && self.playhead_ms <= c.end_ms).map(|c| c.text.as_str()).unwrap_or("—");

        // Multitrack lane timeline grouped by track name.
        let mut track_names: Vec<String> = Vec::new();
        for c in &doc.clips {
            if !track_names.contains(&c.track) {
                track_names.push(c.track.clone());
            }
        }
        let ph_frac = (self.playhead_ms as f32 / total_ms as f32).clamp(0.0, 1.0);
        let lanes = track_names.into_iter().map(|track| {
            let clips_in_lane: Vec<(usize, &MotionClip)> = doc
                .clips
                .iter()
                .enumerate()
                .filter(|(_, c)| c.track == track)
                .collect();
            let track_label = track.clone();
            let lane_bars = clips_in_lane.into_iter().map(|(i, c)| {
                let start_frac = (c.start_ms as f32 / total_ms as f32).clamp(0.0, 1.0);
                let width_frac = (c.duration_ms as f32 / total_ms as f32).clamp(0.02, 1.0 - start_frac);
                let selected = self.selected_clip == Some(i);
                let kf_dots = c.keyframes.iter().map(|k| {
                    let kf_frac = if c.duration_ms > 0 {
                        (k.time_ms as f32 / c.duration_ms as f32).clamp(0.0, 0.98)
                    } else {
                        0.0
                    };
                    div()
                        .absolute()
                        .left(relative(kf_frac))
                        .bottom(px(2.))
                        .size(px(5.))
                        .rounded(px(3.))
                        .bg(p.accent)
                });
                div()
                    .id(("bar", i))
                    .absolute()
                    .left(relative(start_frac))
                    .w(relative(width_frac))
                    .top(px(2.))
                    .bottom(px(2.))
                    .px(space::XS)
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(if selected { p.accent } else { p.border })
                    .bg(if selected { p.selected } else { p.card })
                    .cursor_pointer()
                    .on_click(press(cx, Act::SelectClip { index: i }))
                    .child(typography::CAPTION.apply(div()).truncate().child(c.label.clone()))
                    .children(kf_dots)
            }).collect::<Vec<_>>();

            h_flex()
                .w_full()
                .gap(space::XS)
                .items_center()
                .child(
                    typography::CAPTION
                        .apply(div())
                        .w(px(72.))
                        .flex_shrink_0()
                        .truncate()
                        .child(track_label),
                )
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .h(px(28.))
                        .rounded(px(6.))
                        .bg(p.pane)
                        .border_1()
                        .border_color(p.border)
                        .overflow_hidden()
                        .children(lane_bars)
                        .child(
                            div()
                                .absolute()
                                .left(relative(ph_frac))
                                .top(px(0.))
                                .bottom(px(0.))
                                .w(px(2.))
                                .bg(p.accent),
                        ),
                )
        }).collect::<Vec<_>>();

        let preview_box = div()
            .w_full()
            .h(px(220.))
            .rounded(px(8.))
            .bg(p.pane)
            .border_1()
            .border_color(p.border)
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .children(self.preview.clone().map(|img| {
                gpui::img(img).w_full().h_full().object_fit(gpui::ObjectFit::Contain)
            }));

        let has_sel = self.selected_clip.is_some_and(|i| i < doc.clips.len());
        let can_split = self
            .selected_clip
            .and_then(|i| doc.clips.get(i))
            .is_some_and(|c| self.playhead_ms > c.start_ms && self.playhead_ms < c.start_ms.saturating_add(c.duration_ms));
        let has_kf_at_ph = self
            .selected_clip
            .and_then(|i| doc.clips.get(i))
            .is_some_and(|c| {
                let local_ms = self.playhead_ms.saturating_sub(c.start_ms).min(c.duration_ms);
                c.keyframes.iter().any(|k| k.time_ms == local_ms)
            });

        let canvas = v_flex()
            .size_full()
            .p(space::MD)
            .gap(space::SM)
            .child(
                h_flex()
                    .gap(space::XS)
                    .child(Button::new("add-clip", t!("Novo clipe")).icon(IconName::Plus).on_click(press(cx, Act::AddClip { track: "camera".into(), start_ms: doc.duration_ms(), duration_ms: 2000, label: format!("Shot {}", doc.clips.len() + 1) })))
                    .child(Button::new("add-cap", t!("Nova legenda")).icon(IconName::Captions).on_click(press(cx, Act::AddCaption { start_ms: self.playhead_ms, end_ms: self.playhead_ms + 1500, text: t!("Legenda").to_owned() })))
                    .child(Button::new("kd-play", if self.playing { t!("Pausar") } else { t!("Tocar") }).icon(if self.playing { IconName::Pause } else { IconName::Play }).on_click(cx.listener(|this, _, _, cx| this.toggle_play(cx))))
                    .child(Button::new("kd-split", t!("Dividir")).icon(IconName::Scissors).disabled(!can_split).on_click(cx.listener(|this, _, window, cx| this.split_selected_clip(window, cx))))
                    .child(Button::new("kd-del-clip", t!("Remover")).icon(IconName::Trash).disabled(!has_sel).on_click(cx.listener(|this, _, window, cx| this.delete_selected_clip(window, cx))))
                    .child(Button::new("srt", t!("Exportar SRT")).kind(ButtonKind::Primary).on_click(cx.listener(|this, _, window, cx| this.doc_export(1, window, cx)))),
            )
            .child(section_label(t!("Prévia"), cx))
            .child(preview_box)
            .child(section_label(t!("Linha do tempo"), cx))
            .child(Slider::new("sl-playhead", t!("Agulha"), norm01(self.playhead_ms as f32, 0.0, total_ms as f32)).on_change(kit::adapt(cx.listener(move |this, v: &f32, window, cx| {
                this.send(Act::Seek { ms: denorm01(*v, 0.0, total_ms as f32).round() as u64 }, window, cx);
            }))))
            .child(v_flex().w_full().gap(space::XS).children(lanes))
            .child(property_row("kd-cap-now", t!("Legenda ativa"), active_caption.to_owned(), cx))
            .into_any_element();

        let fps_idx = FPS_PRESETS.iter().position(|f| (*f - doc.fps).abs() < 0.5).unwrap_or(1);
        let fps_seg = Segmented::new("kd-fps", ["24 fps", "30 fps", "60 fps"], fps_idx)
            .on_select(kit::adapt(cx.listener(|this, idx: &usize, window, cx| {
                this.send(Act::SetFps { fps: FPS_PRESETS[*idx] }, window, cx);
            })));

        let keyframe_panel = self.selected_clip.and_then(|i| doc.clips.get(i)).map(|clip| {
            let local_ms = self.playhead_ms.saturating_sub(clip.start_ms).min(clip.duration_ms);
            let (kx, ky, kscale, kopacity) = render::eval_clip_transform(clip, local_ms);
            v_flex()
                .w_full()
                .gap(space::XS)
                .child(section_label(t!("Quadro-chave"), cx))
                .child(
                    Button::new(
                        "kd-kf-toggle",
                        if has_kf_at_ph {
                            t!("Remover quadro-chave")
                        } else {
                            t!("Quadro-chave")
                        },
                    )
                    .icon(if has_kf_at_ph { IconName::Minus } else { IconName::Plus })
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_keyframe_at_playhead(window, cx))),
                )
                .child(property_row("kd-kf-t", t!("Agulha"), format!("{} ms", local_ms), cx))
                .child(
                    Stepper::new("kd-kf-x", "X", kx.round() as i64, -320..=320)
                        .step(10)
                        .unit(" px")
                        .on_change(kit::adapt(cx.listener(|this, v: &i64, window, cx| {
                            let val = *v as f32;
                            this.set_keyframe_field(window, cx, |kf| kf.x = val);
                        }))),
                )
                .child(
                    Stepper::new("kd-kf-y", "Y", ky.round() as i64, -180..=180)
                        .step(10)
                        .unit(" px")
                        .on_change(kit::adapt(cx.listener(|this, v: &i64, window, cx| {
                            let val = *v as f32;
                            this.set_keyframe_field(window, cx, |kf| kf.y = val);
                        }))),
                )
                .child(
                    Stepper::new("kd-kf-scale", t!("Escala"), (kscale * 100.0).round() as i64, 10..=400)
                        .step(10)
                        .unit("%")
                        .on_change(kit::adapt(cx.listener(|this, v: &i64, window, cx| {
                            let val = *v as f32 / 100.0;
                            this.set_keyframe_field(window, cx, |kf| kf.scale = val);
                        }))),
                )
                .child(
                    Stepper::new("kd-kf-opacity", t!("Opacidade"), (kopacity * 100.0).round() as i64, 0..=100)
                        .step(5)
                        .unit("%")
                        .on_change(kit::adapt(cx.listener(|this, v: &i64, window, cx| {
                            let val = *v as f32 / 100.0;
                            this.set_keyframe_field(window, cx, |kf| kf.opacity = val);
                        }))),
                )
        });

        let right = v_flex()
            .p(space::SM)
            .gap(space::SM)
            .child(section_label(t!("Sequência"), cx))
            .child(fps_seg)
            .child(property_row("kd-dur", t!("Duração"), format!("{} ms", doc.duration_ms()), cx))
            .child(property_row("kd-ph", t!("Agulha"), format!("{} ms", self.playhead_ms), cx))
            .children(keyframe_panel)
            .child(Button::new("exp-cut", t!("Exportar cutscene")).on_click(cx.listener(|this, _, window, cx| this.doc_export(2, window, cx))))
            .child(Button::new("exp-gif", t!("Exportar GIF")).on_click(cx.listener(|this, _, window, cx| this.doc_export(4, window, cx))))
            .child(Button::new("exp-png", t!("Exportar PNG")).on_click(cx.listener(|this, _, window, cx| this.doc_export(5, window, cx))))
            .into_any_element();

        let status = format!("{:.0} fps · {} ms · {} {}", doc.fps, doc.duration_ms(), doc.clips.len(), t!("Clipes"));
        let content = workspace_shell_full(AppId::Kadrel, header, left, canvas, right, status, cx);
        self.document_window(content, Act::Undo, Act::Redo, window, cx)
    }
}

fn main() {
    suite::run::<KadrelApp>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_file_round_trip() {
        let doc = <KadrelApp as DocApp>::Doc::default();
        let format = &KadrelApp::FORMATS[0];
        let bytes = format.encode.unwrap()(&doc).unwrap();
        assert_eq!(format.decode.unwrap()(&bytes).unwrap(), doc);
        assert!(format.decode.unwrap()(b"{").is_err());
    }

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<KadrelApp>().check)().unwrap();
    }
}
