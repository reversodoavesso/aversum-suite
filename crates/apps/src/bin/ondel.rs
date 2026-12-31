//! Ondel Audio: DAW, SFX, mixing and soundtrack cues.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

use apps::creative::{
    Header, denorm01, norm01, recovery::{Draft, DraftApp}, property_row,
    workspace_shell_full, DocApp, DocFiles, DocSession, Format,
};
use creative::{
    Actor, AppId, AudioDoc, AudioTrack, History, StudioProject, compile_audio_bank,

};
use kit::{Stepper, Waveform};
#[path = "ondel/ops.rs"]
mod ops;
#[path = "ondel/playback.rs"]
mod playback;
#[path = "ondel/recording.rs"]
mod recording;
use suite::prelude::*;

const LUFS_PRESETS: [f32; 3] = [-14.0, -16.0, -23.0];

fn fmt_time(ms: u64) -> String {
    let secs = ms / 1000;
    let tenths = (ms % 1000) / 100;
    format!("{:02}:{:02}.{tenths}", secs / 60, secs % 60)
}

fn fmt_db(db: f32) -> String {
    if db <= -119.5 { "-∞ dB".into() } else { format!("{db:+.1} dB") }
}

acts! {
    OpenProject { path: String },
    GetDoc,
    RenderPreview {
        #[serde(default)]
        max_size: Option<u32>,
        #[serde(default)]
        region: Option<apps::mcp_image::CropRegion>,
    },
    AddTrack { name: String },
    UpdateTrack {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        gain_db: Option<f32>,
        #[serde(default)]
        pan: Option<f32>,
        #[serde(default)]
        muted: Option<bool>,
        #[serde(default)]
        solo: Option<bool>,
        #[serde(default)]
        eq_low_db: Option<f32>,
        #[serde(default)]
        eq_high_db: Option<f32>,
        #[serde(default)]
        trim_start_ms: Option<u64>,
        #[serde(default)]
        trim_end_ms: Option<u64>,
    },
    RemoveTrack {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
    },
    ImportAudio {
        path: String,
        #[serde(default)]
        name: Option<String>,
    },
    AnalyzeMix,
    SelectTrack { index: usize },
    SetGain { id: String, gain_db: f32 },
    SetPan { id: String, pan: f32 },
    ToggleMute { id: String },
    SetLufs { target_lufs: f32 },
    ExportBank,
    Undo,
    Redo,
}

struct OndelApp {
    recovery: Draft,
    project: Option<StudioProject>,
    files: DocFiles<AudioDoc>,
    selected: Option<usize>,
    engine: playback::AudioEngine,
    meter_task: Option<gpui::Task<()>>,
}

impl OndelApp {
    fn start_meter_poll(&mut self, cx: &mut Context<Self>) {
        if self.meter_task.is_some() {
            return;
        }
        self.meter_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(50)).await;
                let keep_going = this.update(cx, |app, cx| {
                    cx.notify();
                    if app.engine.is_playing() {
                        true
                    } else {
                        app.meter_task = None;
                        false
                    }
                }).unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    fn toggle_play(&mut self, cx: &mut Context<Self>) {
        if self.engine.is_playing() {
            self.engine.pause();
            self.meter_task = None;
            cx.notify();
            return;
        }
        let doc = self.files.committed();
        match recording::mix_doc(doc) {
            Ok(mix) if !mix.is_empty() => {
                let start = self.engine.position_frame();
                let total = (mix.len() / 2) as u64;
                let start = if start >= total { 0 } else { start };
                self.engine.play(mix, doc.sample_rate_hz, start);
                self.start_meter_poll(cx);
            }
            Ok(_) => {}
            Err(_) => {}
        }
        cx.notify();
    }

    fn stop_playback(&mut self, cx: &mut Context<Self>) {
        self.engine.stop();
        self.meter_task = None;
        cx.notify();
    }

    fn max_doc_frames(doc: &AudioDoc) -> u64 {
        doc.tracks
            .iter()
            .filter_map(|tr| {
                let src = doc.sources.get(&tr.id)?;
                let start = (tr.trim_start_ms.saturating_mul(u64::from(doc.sample_rate_hz))) / 1000;
                let end = tr
                    .trim_end_ms
                    .map(|ms| (ms.saturating_mul(u64::from(doc.sample_rate_hz))) / 1000)
                    .unwrap_or(src.frames)
                    .min(src.frames);
                Some(end.saturating_sub(start))
            })
            .max()
            .unwrap_or(0)
    }

    fn update_track(&mut self, action_name: &'static str, id: &str, f: impl FnOnce(&mut AudioTrack), window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.files.committed().clone();
        if let Some(tr) = next.tracks.iter_mut().find(|t| t.id == id) {
            f(tr);
            self.files.history_mut().push(action_name, Actor::Human, next);
            self.checkpoint(window, cx);
            cx.notify();
        }
    }
}

impl EventEmitter<Note> for OndelApp {}

impl DocApp for OndelApp {
    type Doc = AudioDoc;
    const APP: AppId = AppId::Ondel;

    const FORMATS: &'static [Format<Self::Doc>] = &[
        Format::json(m!("Documento"), "audio.json"),
        Format::export(m!("Exportar banco"), "bank.json", |doc| Ok(serde_json::to_vec_pretty(&compile_audio_bank(doc))?)),
        Format::new("WAV", "wav", |d| recording::encode(d, false), |b| recording::decode(b, "wav")),
        Format::new("FLAC", "flac", |d| recording::encode(d, true), |b| recording::decode(b, "flac")),
        Format::import("MP3", "mp3", |b| recording::decode(b, "mp3")),
        Format::import("Ogg", "ogg", |b| recording::decode(b, "ogg")),
    ];

    fn validate(doc: &Self::Doc) -> anyhow::Result<()> {
        anyhow::ensure!(doc.sample_rate_hz > 0 && doc.target_lufs.is_finite(), "{}", t!("Formato inválido."));
        let mut ids = std::collections::HashSet::new();
        for t in &doc.tracks {
            anyhow::ensure!(
                !t.id.trim().is_empty() && ids.insert(&t.id) && t.gain_db.is_finite() && t.pan.is_finite(),
                "{}", t!("Formato inválido.")
            );
        }
        Ok(())
    }
    fn dependencies(doc: &Self::Doc) -> Vec<String> {
        let mut out: Vec<String> = doc.tracks.iter().filter_map(|t| t.asset_id.clone()).collect();
        out.sort();
        out.dedup();
        out
    }
    fn doc_open_history(&mut self, cx: &mut Context<Self>) { self.open_history_view(cx); }
    fn doc_recover_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.recover_latest_draft(window, cx); }
    fn doc_flush_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.checkpoint_now(window, cx); }
    fn reference(doc: &mut Self::Doc, id: &str, path: &std::path::Path) -> anyhow::Result<()> {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
        let bytes = std::fs::read(path)?;
        let decoded = recording::decode(&bytes, &ext)?;
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        if let Some((key, src)) = decoded.sources.into_iter().next() {
            if !doc.tracks.iter().any(|t| t.id == key || t.asset_id.as_deref() == Some(id)) {
                doc.sources.insert(key.clone(), src);
                doc.tracks.push(AudioTrack { id: key, name, gain_db: 0.0, pan: 0.0, muted: false, asset_id: Some(id.to_owned()), ..Default::default() });
            }
        }
        Ok(())
    }

    fn doc_files(&mut self) -> &mut DocFiles<Self::Doc> { &mut self.files }
    fn blank(&mut self) -> Self::Doc { Self::Doc::default() }

    fn doc_replaced(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.engine.stop();
        self.meter_task = None;
        self.refresh_view();
        self.checkpoint(window, cx);
    }
}

impl DraftApp for OndelApp {
    fn draft(&mut self) -> (&mut Draft, &mut History<Self::Doc>) {
        (&mut self.recovery, self.files.history_mut())
    }

    fn restored(&mut self, project: Option<StudioProject>, doc: Option<Self::Doc>) {
        self.engine.stop();
        self.meter_task = None;
        self.project = project;
        self.files.replace(doc.unwrap_or_default(), None);
        self.refresh_view();
    }

    fn refresh_view(&mut self) {
        self.selected = None;
    }
}

impl Part for OndelApp {
    type Act = Act;
    const INFO: Info = Info::app("ondel", "Ondel Audio", IconName::Music, Group::Apps, 1160., 740.)
        .commands(&[
            Command::reaches("open-project", "Opens a studio.json project folder", m!("Abre uma pasta de projeto studio.json.")).with(r#"{"path":"C:/games/demo"}"#),
            Command::read("get-doc", "Returns session sample rate, target LUFS and every track's mix, EQ and trim settings").private(),
            Command::read("render-preview", "Renders the multitrack waveform and mixer overview as an in-memory PNG image").with(r#"{"max_size":768}"#).private(),
            Command::change("add-track", "Adds an audio track").with(r#"{"name":"Ambience"}"#),
            Command::change("update-track", "Updates a track's name, gain, pan, mute, solo, EQ or trim in-place").with(r#"{"index":0,"gain_db":-2.0,"pan":0.1,"solo":false,"eq_low_db":1.5,"eq_high_db":0.0}"#),
            Command::change("remove-track", "Removes an audio track by index or id (undoable)").with(r#"{"index":0}"#),
            Command::reaches("import-audio", "Imports a WAV/FLAC/MP3/OGG file from disk as a new track", m!("Importa um arquivo de áudio do disco.")).with(r#"{"path":"C:/audio/cue.wav","name":"Cue"}"#),
            Command::read("analyze-mix", "Computes mixed duration, peak dBFS, RMS and approximate LUFS").private(),
            Command::read("select-track", "Selects a track by index").with(r#"{"index":0}"#),
            Command::change("set-gain", "Sets track gain in dB").with(r#"{"id":"trk-1","gain_db":-3.0}"#),
            Command::change("set-pan", "Sets stereo pan from -1 to 1").with(r#"{"id":"trk-1","pan":0.0}"#),
            Command::change("toggle-mute", "Toggles mute state on a track").with(r#"{"id":"trk-1"}"#),
            Command::change("set-lufs", "Sets mastering loudness target").with(r#"{"target_lufs":-14.0}"#),
            Command::read("export-bank", "Exports audio bank JSON for Gravora Engine").private(),
            Command::change("undo", "Undoes the last edit"),
            Command::change("redo", "Redoes the last undone edit"),
        ])
        .built();

    fn new(_: &mut Window, _: &mut Context<Self>) -> Self {
        Self {
            recovery: Draft::default(),
            project: None,
            files: DocFiles::of(DocSession::with_depth(AudioDoc::default(), 63)),
            selected: None,
            engine: playback::AudioEngine::new(),
            meter_task: None,
        }
    }

    fn begin(&mut self, args: Vec<std::ffi::OsString>, _: &mut Window, cx: &mut Context<Self>) {
        self.start_draft(args, cx);
    }

    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.engine.stop();
        self.meter_task = None;
        self.leave_draft(window, cx)
    }

    fn title(&self, _: &gpui::App) -> SharedString { self.files.title(Self::INFO.title()) }

    fn background_read(&self, act: Act) -> Option<Box<dyn FnOnce() -> Outcome + Send>> {
        let Act::RenderPreview { max_size, region } = act else { return None };
        if !self.recovery.ready() { return None; }
        let doc = self.files.committed().clone();
        let selected = self.selected;
        let args = ops::PreviewArgs { max_size, region };
        Some(Box::new(move || ops::render_preview_value(&doc, selected, &args).map_err(Refusal::Failed)))
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        if !self.recovery.ready() && !matches!(&act, Act::OpenProject { .. }) { return Err(Refusal::Failed(t!("Abrindo").into())); }
        match act {
            Act::OpenProject { path } => return self.restore(Some(path.into()), cx),
            Act::GetDoc => return Ok(ops::doc_summary(self.files.committed(), self.selected)),
            Act::RenderPreview { .. } => return Err(Refusal::Failed("preview requires a background request".into())),
            Act::AddTrack { name } => {
                let name = name.trim().to_owned();
                if name.is_empty() {
                    return Err(Refusal::Wrong("track name is empty".into()));
                }
                let mut next = self.files.committed().clone();
                let id = format!("trk-{}", next.tracks.len() + 1);
                next.tracks.push(AudioTrack { id, name, gain_db: 0.0, pan: 0.0, muted: false, asset_id: None, ..Default::default() });
                self.selected = Some(next.tracks.len() - 1);
                self.files.history_mut().push("add-track", Actor::Human, next);
            }
            Act::UpdateTrack { index, id, name, gain_db, pan, muted, solo, eq_low_db, eq_high_db, trim_start_ms, trim_end_ms } => {
                let mut next = self.files.committed().clone();
                let ti = ops::resolve_track(&next, index, id.as_deref()).map_err(Refusal::Wrong)?;
                let t = &mut next.tracks[ti];
                if let Some(n) = name.filter(|s| !s.trim().is_empty()) { t.name = n.trim().to_owned(); }
                if let Some(v) = gain_db { t.gain_db = v.clamp(-60.0, 12.0); }
                if let Some(v) = pan { t.pan = v.clamp(-1.0, 1.0); }
                if let Some(v) = muted { t.muted = v; }
                if let Some(v) = solo { t.solo = v; }
                if let Some(v) = eq_low_db { t.eq_low_db = v.clamp(-12.0, 12.0); }
                if let Some(v) = eq_high_db { t.eq_high_db = v.clamp(-12.0, 12.0); }
                if let Some(v) = trim_start_ms { t.trim_start_ms = v; }
                if let Some(v) = trim_end_ms { t.trim_end_ms = (v > 0).then_some(v); }
                self.selected = Some(ti);
                self.files.history_mut().push("update-track", Actor::Human, next);
            }
            Act::RemoveTrack { index, id } => {
                let mut next = self.files.committed().clone();
                let ti = ops::resolve_track(&next, index, id.as_deref()).map_err(Refusal::Wrong)?;
                let removed = next.tracks.remove(ti);
                next.sources.remove(&removed.id);
                self.selected = (!next.tracks.is_empty()).then(|| ti.min(next.tracks.len() - 1));
                self.files.history_mut().push("remove-track", Actor::Human, next);
            }
            Act::ImportAudio { path, name } => {
                let p = std::path::Path::new(&path);
                let ext = p.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
                let bytes = std::fs::read(p).map_err(|e| Refusal::Failed(e.to_string()))?;
                let decoded = recording::decode(&bytes, &ext).map_err(|e| Refusal::Failed(format!("{e:#}")))?;
                let mut next = self.files.committed().clone();
                if next.sources.is_empty() {
                    next.sample_rate_hz = decoded.sample_rate_hz;
                }
                let track_name = name
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| p.file_stem().unwrap_or_default().to_string_lossy().into_owned());
                if let Some((_, src)) = decoded.sources.into_iter().next() {
                    let id = (next.tracks.len() + 1..)
                        .map(|n| format!("trk-{n}"))
                        .find(|cand| next.tracks.iter().all(|t| t.id != *cand))
                        .unwrap_or_else(|| format!("trk-{}", next.tracks.len() + 1));
                    next.sources.insert(id.clone(), src);
                    next.tracks.push(AudioTrack { id: id.clone(), name: track_name, ..Default::default() });
                    let idx = next.tracks.len() - 1;
                    self.selected = Some(idx);
                    self.files.history_mut().push("import-audio", Actor::Human, next);
                    self.checkpoint(window, cx);
                    return Ok(serde_json::json!({ "index": idx, "id": id }));
                }
                return Err(Refusal::Failed("no audio decoded".into()));
            }
            Act::AnalyzeMix => return ops::analyze_mix(self.files.committed()).map_err(Refusal::Failed),
            Act::SelectTrack { index } => {
                if index < self.files.committed().tracks.len() {
                    self.selected = Some(index);
                }
            }
            Act::SetGain { id, gain_db } => {
                let mut next = self.files.committed().clone();
                let Some(t) = next.tracks.iter_mut().find(|t| t.id == id) else {
                    return Err(Refusal::Failed("track not found".into()));
                };
                t.gain_db = gain_db.clamp(-60.0, 12.0);
                self.files.history_mut().push("set-gain", Actor::Human, next);
            }
            Act::SetPan { id, pan } => {
                let mut next = self.files.committed().clone();
                let Some(t) = next.tracks.iter_mut().find(|t| t.id == id) else {
                    return Err(Refusal::Failed("track not found".into()));
                };
                t.pan = pan.clamp(-1.0, 1.0);
                self.files.history_mut().push("set-pan", Actor::Human, next);
            }
            Act::ToggleMute { id } => {
                let mut next = self.files.committed().clone();
                let Some(t) = next.tracks.iter_mut().find(|t| t.id == id) else {
                    return Err(Refusal::Failed("track not found".into()));
                };
                t.muted = !t.muted;
                self.files.history_mut().push("toggle-mute", Actor::Human, next);
            }
            Act::SetLufs { target_lufs } => {
                let mut next = self.files.committed().clone();
                next.target_lufs = target_lufs.clamp(-30.0, -6.0);
                self.files.history_mut().push("set-lufs", Actor::Human, next);
            }
            Act::ExportBank => {
                return Ok(compile_audio_bank(self.files.committed()));
            }
            Act::Undo => { let _ = self.files.undo(); }
            Act::Redo => { let _ = self.files.redo(); }
        }
        self.checkpoint(window, cx);
        done()
    }
}

impl Render for OndelApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(state) = self.recovery.opening(cx) { return state; }
        let header = Header::new(AppId::Ondel)
            .files(&self.files)
            .project(self.project.as_ref().map(|p| p.manifest.name.clone()))
            .pending(self.project.as_ref().map_or(0, StudioProject::dirty_count))
            .history(self.files.can_undo(), self.files.can_redo())
            .on_undo(press(cx, Act::Undo))
            .on_redo(press(cx, Act::Redo))
            .render(cx);
        let header = self.version_header(header, cx);
        let doc = self.files.committed();
        let is_playing = self.engine.is_playing();
        let pos_ms = self.engine.position_ms();
        let max_frames = Self::max_doc_frames(doc);
        let dur_ms = if doc.sample_rate_hz > 0 {
            max_frames.saturating_mul(1000) / u64::from(doc.sample_rate_hz)
        } else {
            self.engine.duration_ms()
        };
        let playhead_share = if max_frames > 0 {
            (self.engine.position_frame() as f32 / max_frames as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let peak_db = self.engine.peak_db();
        let rms_db = self.engine.rms_db();
        let meter_text = format!("{} · {} {} · RMS {}", fmt_time(pos_ms), t!("Pico"), fmt_db(peak_db), fmt_db(rms_db));

        let left = v_flex()
            .p(space::SM)
            .gap(space::XS)
            .child(section_label(t!("Faixas"), cx))
            .children(doc.tracks.iter().enumerate().map(|(i, tr)| {
                let sub = if tr.muted {
                    t!("Mudo").to_owned()
                } else if tr.solo {
                    format!("Solo · {:+.1} dB", tr.gain_db)
                } else {
                    format!("{:+.1} dB", tr.gain_db)
                };
                ListRow::new(("tr", i), tr.name.clone())
                    .subtitle(sub)
                    .selected(self.selected == Some(i))
                    .on_click(press(cx, Act::SelectTrack { index: i }))
            }))
            .into_any_element();

        let lanes = doc.tracks.iter().enumerate().map(|(i, tr)| {
            let wave = doc.sources.get(&tr.id).map(|s| (s.peaks.clone(), s.frames));
            let flags = match (tr.muted, tr.solo) {
                (true, true) => " [M·S]",
                (true, false) => " [M]",
                (false, true) => " [S]",
                (false, false) => "",
            };
            let sr = doc.sample_rate_hz;
            let track_trim_start = tr.trim_start_ms;
            let track_trim_end = tr.trim_end_ms;
            v_flex()
                .w_full()
                .p(space::SM)
                .gap(space::XS)
                .rounded(px(8.))
                .border_1()
                .border_color(kit::Palette::get(cx).border)
                .child(
                    h_flex()
                        .justify_between()
                        .child(format!("{}{flags}", tr.name))
                        .child(format!("{:+.1} dB · pan {:+.2}", tr.gain_db, tr.pan)),
                )
                .children(wave.map(|(peaks, frames)| {
                    let clip_dur_ms = if sr > 0 { frames.saturating_mul(1000) / u64::from(sr) } else { 0 };
                    let from_share = if clip_dur_ms > 0 { (track_trim_start as f32 / clip_dur_ms as f32).clamp(0.0, 1.0) } else { 0.0 };
                    let to_share = match track_trim_end {
                        Some(end_ms) if clip_dur_ms > 0 => (end_ms as f32 / clip_dur_ms as f32).clamp(from_share, 1.0),
                        _ => 1.0,
                    };
                    div().h(px(40.)).w_full().child(
                        Waveform::new(("wf", i), tr.name.clone(), peaks)
                            .at(playhead_share)
                            .part(from_share, to_share)
                            .on_seek(kit::adapt(cx.listener(move |this, share: &f32, _, cx| {
                                let total = Self::max_doc_frames(this.files.committed());
                                let target = (*share * total as f32).round() as u64;
                                this.engine.seek_frame(target);
                                cx.notify();
                            }))),
                    )
                }))
        });

        let canvas = v_flex()
            .size_full()
            .p(space::MD)
            .gap(space::SM)
            .child(
                h_flex()
                    .gap(space::XS)
                    .items_center()
                    .flex_wrap()
                    .child(
                        Button::new("on-play", if is_playing { t!("Pausar") } else { t!("Reproduzir") })
                            .icon(if is_playing { IconName::Pause } else { IconName::Play })
                            .kind(ButtonKind::Primary)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_play(cx))),
                    )
                    .child(
                        Button::new("on-stop", t!("Parar"))
                            .icon(IconName::Square)
                            .on_click(cx.listener(|this, _, _, cx| this.stop_playback(cx))),
                    )
                    .child(
                        Button::new("on-sfx", t!("Gerar SFX"))
                            .icon(IconName::Sparkles)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let mut next = this.files.committed().clone();
                                let sr = next.sample_rate_hz.max(8_000);
                                let step = next.tracks.len() as f32;
                                let freq = 440.0 * 2.0_f32.powf((step * 2.0).rem_euclid(12.0) / 12.0);
                                let (mut track, rec) = recording::synth_cue(freq, 500, sr);
                                if next.tracks.iter().any(|t| t.id == track.id) {
                                    track.id = format!("{}-{}", track.id, next.tracks.len() + 1);
                                }
                                let id = track.id.clone();
                                next.sources.insert(id, rec);
                                next.tracks.push(track);
                                this.selected = Some(next.tracks.len() - 1);
                                this.files.history_mut().push("gen-sfx", Actor::Human, next);
                                this.checkpoint(window, cx);
                                cx.notify();
                            })),
                    )
                    .child(Button::new("add-trk", t!("Nova faixa")).icon(IconName::Plus).on_click(press(cx, Act::AddTrack { name: format!("Track {}", doc.tracks.len() + 1) })))
                    .child(Button::new("exp", t!("Exportar banco")).on_click(cx.listener(|this, _, window, cx| this.doc_export(1, window, cx))))
                    .child(div().ml_auto().text_color(kit::Palette::get(cx).text_muted).child(meter_text.clone())),
            )
            .children(lanes)
            .into_any_element();

        let lufs_idx = LUFS_PRESETS.iter().position(|v| (*v - doc.target_lufs).abs() < 0.5).unwrap_or(0);
        let lufs_seg = Segmented::new("on-lufs", ["-14 LUFS", "-16 LUFS", "-23 LUFS"], lufs_idx)
            .on_select(kit::adapt(cx.listener(|this, idx: &usize, window, cx| {
                this.send(Act::SetLufs { target_lufs: LUFS_PRESETS[*idx] }, window, cx);
            })));

        let selected = self.selected.and_then(|i| doc.tracks.get(i)).cloned();
        let target_lufs = doc.target_lufs;
        let sr = doc.sample_rate_hz;
        let right = v_flex()
            .p(space::SM)
            .gap(space::SM)
            .child(section_label(t!("Saída"), cx))
            .child(property_row("on-sr", "Sample rate", format!("{} Hz", doc.sample_rate_hz), cx))
            .child(lufs_seg)
            .when_some(selected, |d, tr| {
                let id_gain = tr.id.clone();
                let id_pan = tr.id.clone();
                let id_mute = tr.id.clone();
                let id_solo = tr.id.clone();
                let id_ts = tr.id.clone();
                let id_te = tr.id.clone();
                let id_eql = tr.id.clone();
                let id_eqh = tr.id.clone();
                let id_norm = tr.id.clone();
                let id_del = tr.id.clone();
                let clip_ms = doc
                    .sources
                    .get(&tr.id)
                    .map(|s| if sr > 0 { s.frames.saturating_mul(1000) / u64::from(sr) } else { 0 })
                    .unwrap_or(60_000)
                    .max(50);
                let clip_ms_i64 = clip_ms.min(i64::MAX as u64) as i64;
                let trim_start = (tr.trim_start_ms as i64).clamp(0, clip_ms_i64);
                let trim_end = (tr.trim_end_ms.unwrap_or(clip_ms) as i64).clamp(0, clip_ms_i64);
                d.child(section_label(tr.name.clone(), cx))
                    .child(property_row("on-g", t!("Ganho"), format!("{:+.1} dB", tr.gain_db), cx))
                    .child(Slider::new("sl-gain", t!("Ganho"), norm01(tr.gain_db, -60.0, 12.0)).on_change(kit::adapt(cx.listener(move |this, v: &f32, window, cx| {
                        this.send(Act::SetGain { id: id_gain.clone(), gain_db: denorm01(*v, -60.0, 12.0) }, window, cx);
                    }))))
                    .child(property_row("on-p", "Pan", format!("{:+.2}", tr.pan), cx))
                    .child(Slider::new("sl-pan", "Pan", norm01(tr.pan, -1.0, 1.0)).on_change(kit::adapt(cx.listener(move |this, v: &f32, window, cx| {
                        this.send(Act::SetPan { id: id_pan.clone(), pan: denorm01(*v, -1.0, 1.0) }, window, cx);
                    }))))
                    .child(Switch::new("sw-mute", t!("Silenciar faixa"), tr.muted).on_change(kit::adapt(cx.listener(move |this, _: &bool, window, cx| {
                        this.send(Act::ToggleMute { id: id_mute.clone() }, window, cx);
                    }))))
                    .child(Switch::new("sw-solo", t!("Solo"), tr.solo).on_change(kit::adapt(cx.listener(move |this, on: &bool, window, cx| {
                        let on = *on;
                        this.update_track("toggle-solo", &id_solo, |t| t.solo = on, window, cx);
                    }))))
                    .child(property_row("on-ts", t!("Trim início"), format!("{trim_start} ms"), cx))
                    .child(Stepper::new("st-trim-start", t!("Trim início"), trim_start, 0..=clip_ms_i64).step(50).unit(" ms").on_change(kit::adapt(cx.listener(move |this, v: &i64, window, cx| {
                        let ms = (*v).max(0) as u64;
                        this.update_track("trim-start", &id_ts, |t| t.trim_start_ms = ms, window, cx);
                    }))))
                    .child(property_row("on-te", t!("Trim fim"), format!("{trim_end} ms"), cx))
                    .child(Stepper::new("st-trim-end", t!("Trim fim"), trim_end, 0..=clip_ms_i64).step(50).unit(" ms").on_change(kit::adapt(cx.listener(move |this, v: &i64, window, cx| {
                        let ms = (*v).max(0) as u64;
                        this.update_track("trim-end", &id_te, |t| t.trim_end_ms = Some(ms), window, cx);
                    }))))
                    .child(property_row("on-eql", t!("EQ Graves"), format!("{:+.1} dB", tr.eq_low_db), cx))
                    .child(Slider::new("sl-eq-low", t!("EQ Graves"), norm01(tr.eq_low_db, -12.0, 12.0)).on_change(kit::adapt(cx.listener(move |this, v: &f32, window, cx| {
                        let db = denorm01(*v, -12.0, 12.0);
                        this.update_track("eq-low", &id_eql, |t| t.eq_low_db = db, window, cx);
                    }))))
                    .child(property_row("on-eqh", t!("EQ Agudos"), format!("{:+.1} dB", tr.eq_high_db), cx))
                    .child(Slider::new("sl-eq-high", t!("EQ Agudos"), norm01(tr.eq_high_db, -12.0, 12.0)).on_change(kit::adapt(cx.listener(move |this, v: &f32, window, cx| {
                        let db = denorm01(*v, -12.0, 12.0);
                        this.update_track("eq-high", &id_eqh, |t| t.eq_high_db = db, window, cx);
                    }))))
                    .child(
                        Button::new("btn-norm", t!("Normalizar"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let rms = recording::track_rms_db(this.files.committed(), &id_norm).ok();
                                if let Some(rms_db) = rms && rms_db > -110.0 {
                                    let delta = (target_lufs - rms_db).clamp(-60.0, 12.0);
                                    this.update_track("normalize", &id_norm, |t| t.gain_db = delta, window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("btn-del-trk", t!("Remover faixa"))
                            .icon(IconName::Trash)
                            .kind(ButtonKind::Danger)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let mut next = this.files.committed().clone();
                                if let Some(pos) = next.tracks.iter().position(|t| t.id == id_del) {
                                    next.tracks.remove(pos);
                                    if !next.tracks.iter().any(|t| t.id == id_del) {
                                        next.sources.remove(&id_del);
                                    }
                                    this.selected = if next.tracks.is_empty() {
                                        None
                                    } else {
                                        Some(pos.min(next.tracks.len() - 1))
                                    };
                                    this.files.history_mut().push("remove-track", Actor::Human, next);
                                    this.checkpoint(window, cx);
                                    cx.notify();
                                }
                            })),
                    )
            })
            .into_any_element();

        let status = format!(
            "{} / {} · {} {} · RMS {} · {} Hz · {:.1} LUFS · {} {}",
            fmt_time(pos_ms),
            fmt_time(dur_ms),
            t!("Pico"),
            fmt_db(peak_db),
            fmt_db(rms_db),
            doc.sample_rate_hz,
            doc.target_lufs,
            doc.tracks.len(),
            t!("Faixas"),
        );
        let content = workspace_shell_full(AppId::Ondel, header, left, canvas, right, status, cx);
        self.document_window(content, Act::Undo, Act::Redo, window, cx)
    }
}

fn main() {
    suite::run::<OndelApp>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_file_round_trip() {
        let doc = <OndelApp as DocApp>::Doc::default();
        let format = &OndelApp::FORMATS[0];
        let bytes = format.encode.unwrap()(&doc).unwrap();
        assert_eq!(format.decode.unwrap()(&bytes).unwrap(), doc);
        assert!(format.decode.unwrap()(b"{").is_err());
    }

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<OndelApp>().check)().unwrap();
    }
}
