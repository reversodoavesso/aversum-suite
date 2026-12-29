//! Interactive dialogue node graph, inspector and play-test simulator for Tablen Codex.

use apps::canvas2d::{self, Canvas2D, Label, Painter, PointerButton, PointerEvent, PointerKind, Stroke};
use apps::creative::recovery::DraftApp;
use creative::dialogue::{
    self, ChoiceField, DialogueRunner, EdgeKind, EntryField, RunState, TranscriptEvent,
};
use creative::geom2d::{Rect2, Vec2};
use creative::{Actor, CodexDoc};
use gpui::{
    InteractiveElement, IntoElement, ParentElement, SharedString, StatefulInteractiveElement,
    Styled, Window, div, px,
};
use kit::{Badge, Button, ButtonKind, IconName, ListRow, Palette, Tone, h_flex, section_label, tokens::radius, v_flex};
use suite::prelude::*;

pub const NODE_W: f32 = 224.0;
pub const NODE_H: f32 = 96.0;
const CELL_W: f32 = 300.0;
const CELL_H: f32 = 148.0;
const ORIGIN: Vec2 = Vec2::new(40.0, 40.0);

pub struct GraphState {
    pub canvas: Canvas2D,
    pub selected: Option<usize>,
    pub runner: Option<DialogueRunner>,
    pub runner_error: Option<String>,
    pub speaker_input: Entity<InputState>,
    pub line_input: Entity<InputState>,
    pub next_input: Entity<InputState>,
    pub cond_input: Entity<InputState>,
    pub effect_input: Entity<InputState>,
    pub choice_input: Entity<InputState>,
    pub choice_target_input: Entity<InputState>,
}

impl GraphState {
    pub fn new(window: &mut Window, cx: &mut Context<crate::TablenApp>) -> Self {
        let mut canvas = Canvas2D::new(1.0, false).with_grid(40.0, 4).with_unit("px");
        canvas.options.show_rulers = false;
        canvas.options.show_axes = false;
        Self {
            canvas,
            selected: None,
            runner: None,
            runner_error: None,
            speaker_input: text_field(t!("Personagem"), window, cx),
            line_input: text_field(t!("Fala"), window, cx),
            next_input: text_field(t!("Próximo ID"), window, cx),
            cond_input: text_field(t!("Condição"), window, cx),
            effect_input: text_field(t!("Efeito"), window, cx),
            choice_input: text_field(t!("Texto da escolha"), window, cx),
            choice_target_input: text_field(t!("ID destino"), window, cx),
        }
    }

    pub fn reset(&mut self) {
        self.selected = None;
        self.runner = None;
        self.runner_error = None;
    }

    pub fn fit(&mut self, doc: &CodexDoc) {
        if let Some(bounds) = graph_bounds(doc) {
            self.canvas.fit(bounds);
        }
    }

    pub fn sync_inputs(
        &self,
        doc: &CodexDoc,
        window: &mut Window,
        cx: &mut Context<crate::TablenApp>,
    ) {
        let Some(entry) = self.selected.and_then(|i| doc.dialogues.get(i)) else {
            return;
        };
        let speaker = entry.speaker.clone();
        let line = entry.line.clone();
        let next = entry.next_id.clone().unwrap_or_default();
        let cond = entry.condition.clone().unwrap_or_default();
        self.speaker_input.update(cx, |f, cx| f.set_value(speaker, window, cx));
        self.line_input.update(cx, |f, cx| f.set_value(line, window, cx));
        self.next_input.update(cx, |f, cx| f.set_value(next, window, cx));
        self.cond_input.update(cx, |f, cx| f.set_value(cond, window, cx));
    }

    pub fn handle_pointer(
        &mut self,
        doc: &CodexDoc,
        event: &PointerEvent,
        window: &mut Window,
        cx: &mut Context<crate::TablenApp>,
    ) {
        if event.kind == PointerKind::Down && event.button == PointerButton::Left {
            self.selected = hit_test(doc, event.world);
            if self.selected.is_some() {
                self.sync_inputs(doc, window, cx);
            }
            cx.notify();
        }
    }

    pub fn start_simulation(&mut self, doc: &CodexDoc) {
        self.runner_error = None;
        let start_id = self
            .selected
            .and_then(|i| doc.dialogues.get(i))
            .or_else(|| doc.dialogues.first())
            .map(|e| e.id.clone());
        let Some(id) = start_id else {
            self.runner = None;
            return;
        };
        match DialogueRunner::start(doc, &id, std::collections::BTreeMap::new()) {
            Ok(runner) => self.runner = Some(runner),
            Err(err) => {
                self.runner = None;
                self.runner_error = Some(err.to_string());
            }
        }
    }
}

pub fn node_rect(node: &dialogue::NodeLayout) -> Rect2 {
    let min = node.position(ORIGIN, Vec2::new(CELL_W, CELL_H));
    Rect2 { min, max: Vec2::new(min.x + NODE_W, min.y + NODE_H) }
}

pub fn graph_bounds(doc: &CodexDoc) -> Option<Rect2> {
    let nodes = dialogue::layout(doc);
    if nodes.is_empty() {
        return None;
    }
    let (cols, rows) = dialogue::layout_extent(&nodes);
    let max_x = ORIGIN.x + (cols.saturating_sub(1) as f32) * CELL_W + NODE_W;
    let max_y = ORIGIN.y + (rows.saturating_sub(1) as f32) * CELL_H + NODE_H;
    Some(Rect2 { min: ORIGIN, max: Vec2::new(max_x, max_y) })
}

pub fn hit_test(doc: &CodexDoc, world: Vec2) -> Option<usize> {
    let nodes = dialogue::layout(doc);
    nodes.iter().rev().find(|n| node_rect(n).contains(world)).map(|n| n.entry_index)
}

fn truncate_text(text: &str, max_chars: usize) -> String {
    let single = text.replace(['\n', '\r'], " ");
    let count = single.chars().count();
    if count <= max_chars {
        single
    } else {
        let head: String = single.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{head}…")
    }
}

fn draw_arrow(p: &mut Painter<'_>, from: Vec2, to: Vec2, stroke: Stroke) {
    let mid_x = (from.x + to.x) * 0.5;
    let path = if to.x >= from.x + 20.0 {
        vec![from, Vec2::new(mid_x, from.y), Vec2::new(mid_x, to.y), to]
    } else {
        // Loop / backward edge curves below the nodes.
        let drop_y = from.y.max(to.y) + 54.0;
        vec![
            from,
            Vec2::new(from.x + 24.0, from.y),
            Vec2::new(from.x + 24.0, drop_y),
            Vec2::new(to.x - 24.0, drop_y),
            Vec2::new(to.x - 24.0, to.y),
            to,
        ]
    };
    p.polyline(&path, false, stroke);
    let head = vec![
        to,
        Vec2::new(to.x - 8.0, to.y - 4.5),
        Vec2::new(to.x - 8.0, to.y + 4.5),
    ];
    p.polygon(&head, Some(stroke.color), None);
}

pub fn draw_graph(
    doc: &CodexDoc,
    selected: Option<usize>,
    active_run: Option<usize>,
    p: &mut Painter<'_>,
) {
    let pal = p.palette();
    let nodes = dialogue::layout(doc);
    let edges = dialogue::edges(doc);
    let rects: Vec<Rect2> = nodes.iter().map(node_rect).collect();

    for edge in &edges {
        let (Some(from_r), Some(to_r)) = (rects.get(edge.from), rects.get(edge.to)) else {
            continue;
        };
        let (color, width, offset_y, tag) = match edge.kind {
            EdgeKind::Next => (pal.accent, 1.8, NODE_H * 0.5, None),
            EdgeKind::Choice(ci) => {
                let y = 34.0 + (ci as f32 * 16.0).min(NODE_H - 42.0);
                (pal.warning, 1.6, y, Some(format!("#{}", ci + 1)))
            }
        };
        let start = Vec2::new(from_r.max.x, from_r.min.y + offset_y);
        let end = Vec2::new(to_r.min.x, to_r.min.y + NODE_H * 0.5);
        let stroke = Stroke::new(color, width);
        draw_arrow(p, start, end, stroke);
        if let Some(label_text) = tag {
            let mid = Vec2::new((start.x + end.x) * 0.5, (start.y + end.y) * 0.5);
            p.text(mid, &label_text, &Label::new(10.0, color).centered().pill(pal.card));
        }
    }

    for (idx, node) in nodes.iter().enumerate() {
        let Some(entry) = doc.dialogues.get(idx) else { continue };
        let r = rects[idx];
        let is_sel = selected == Some(idx);
        let is_run = active_run == Some(idx);
        let fill = if is_sel { pal.selected } else { pal.card };
        let border_color = if is_run {
            pal.success
        } else if is_sel {
            pal.accent
        } else if !node.reachable {
            pal.warning
        } else {
            pal.border
        };
        let border_w = if is_sel || is_run { 2.2 } else { 1.2 };
        p.rect(r, Some(fill), Some(Stroke::new(border_color, border_w)));

        // Header bar tint.
        let header = Rect2 { min: r.min, max: Vec2::new(r.max.x, r.min.y + 24.0) };
        p.rect(header, Some(pal.hover), None);

        let speaker = if entry.speaker.trim().is_empty() {
            t!("Narrador")
        } else {
            entry.speaker.as_str()
        };
        let header_text = truncate_text(speaker, 18);
        p.text(
            Vec2::new(r.min.x + 10.0, r.min.y + 12.0),
            &header_text,
            &Label::new(11.5, pal.text).middle(),
        );
        p.text(
            Vec2::new(r.max.x - 10.0, r.min.y + 12.0),
            &truncate_text(&entry.id, 10),
            &Label::new(10.5, pal.text_muted).align(canvas2d::Align::End).middle(),
        );

        let line_text = if entry.line.trim().is_empty() {
            "(".to_owned() + t!("vazio") + ")"
        } else {
            truncate_text(&entry.line, 30)
        };
        p.text(
            Vec2::new(r.min.x + 10.0, r.min.y + 46.0),
            &line_text,
            &Label::new(11.5, pal.text_muted).middle(),
        );

        // Footer badges: choice count or next_id, plus condition/effect flags.
        let footer_text = if !entry.choices.is_empty() {
            format!("{} {}", entry.choices.len(), t!("escolhas"))
        } else if let Some(next) = &entry.next_id {
            format!("→ {}", truncate_text(next, 14))
        } else {
            t!("Fim").to_owned()
        };
        let badge_color = if !entry.choices.is_empty() { pal.warning } else { pal.text_muted };
        p.text(
            Vec2::new(r.min.x + 10.0, r.max.y - 16.0),
            &footer_text,
            &Label::new(10.5, badge_color).middle(),
        );

        let mut flags = Vec::new();
        if entry.condition.as_deref().is_some_and(|c| !c.trim().is_empty()) {
            flags.push("@if");
        }
        if !entry.effects.is_empty() {
            flags.push("@do");
        }
        if !flags.is_empty() {
            p.text(
                Vec2::new(r.max.x - 10.0, r.max.y - 16.0),
                &flags.join(" "),
                &Label::new(10.0, pal.accent).align(canvas2d::Align::End).middle(),
            );
        }
    }
}

pub fn render_graph_view(
    app: &mut crate::TablenApp,
    cx: &mut Context<crate::TablenApp>,
) -> gpui::AnyElement {
    let canvas_el = app
        .graph
        .canvas
        .element("tb-dlg-canvas", |this: &mut crate::TablenApp| &mut this.graph.canvas, cx)
        .named(t!("Grafo de diálogos"))
        .content(|this, p| {
            let active_run = this.graph.runner.as_ref().and_then(DialogueRunner::current_index);
            draw_graph(this.files.committed(), this.graph.selected, active_run, p);
        })
        .on_pointer(|this, ev, window, cx| {
            let doc = this.files.committed().clone();
            this.graph.handle_pointer(&doc, ev, window, cx);
        });

    let zoom = canvas2d::zoom_bar(
        &app.graph.canvas,
        |this: &mut crate::TablenApp| &mut this.graph.canvas,
        |this| graph_bounds(this.files.committed()),
        cx,
    );

    let sim_panel = render_simulator(app, cx);

    v_flex()
        .flex_1()
        .min_h_0()
        .gap(space::SM)
        .child(
            div()
                .flex_1()
                .min_h(px(260.))
                .rounded(radius::MEDIUM)
                .border_1()
                .border_color(Palette::get(cx).border)
                .overflow_hidden()
                .child(canvas_el),
        )
        .child(
            h_flex()
                .gap(space::SM)
                .child(canvas2d::readout(&app.graph.canvas))
                .child(div().flex_1())
                .child(zoom),
        )
        .child(sim_panel)
        .into_any_element()
}

pub fn render_simulator(
    app: &mut crate::TablenApp,
    cx: &mut Context<crate::TablenApp>,
) -> gpui::AnyElement {
    let p = Palette::get(cx);
    let has_dialogues = !app.files.committed().dialogues.is_empty();
    let runner_opt = app.graph.runner.as_ref();

    let state_badge = runner_opt.map(|r| {
        let (label, tone) = match r.state() {
            RunState::Line => (t!("Linha"), Tone::Accent),
            RunState::Choice => (t!("Escolha"), Tone::Warning),
            RunState::Finished => (t!("Concluído"), Tone::Success),
            RunState::Stuck => (t!("Travado"), Tone::Danger),
            RunState::StepLimit => (t!("Limite de passos"), Tone::Danger),
        };
        Badge::new(label, tone)
    });

    let header = h_flex()
        .gap(space::XS)
        .child(section_label(t!("Simular diálogo"), cx))
        .when_some(state_badge, |d, b| d.child(b))
        .child(div().flex_1())
        .child(
            Button::new(
                "dlg-sim-start",
                if runner_opt.is_some() { t!("Reiniciar") } else { t!("Iniciar") },
            )
            .compact()
            .icon(if runner_opt.is_some() { IconName::RotateCcw } else { IconName::Play })
            .disabled(!has_dialogues)
            .on_click(cx.listener(|this, _, _, cx| {
                let doc = this.files.committed().clone();
                this.graph.start_simulation(&doc);
                cx.notify();
            })),
        );

    let mut body = v_flex()
        .p(space::SM)
        .gap(space::XS)
        .rounded(radius::MEDIUM)
        .bg(p.pane)
        .border_1()
        .border_color(p.border)
        .max_h(px(210.))
        .child(header);

    if let Some(err) = &app.graph.runner_error {
        body = body.child(Badge::new(err.clone(), Tone::Danger));
    }

    if let Some(runner) = app.graph.runner.as_ref() {
        let state = runner.state();
        if state == RunState::Line {
            if let Some(entry) = runner.current() {
                body = body.child(
                    h_flex()
                        .gap(space::SM)
                        .child(
                            div()
                                .flex_1()
                                .truncate()
                                .child(format!("{}: {}", entry.speaker, entry.line)),
                        )
                        .child(
                            Button::new("dlg-sim-next", t!("Avançar"))
                                .compact()
                                .kind(ButtonKind::Primary)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(r) = this.graph.runner.as_mut() {
                                        if let Err(e) = r.advance() {
                                            this.graph.runner_error = Some(e.to_string());
                                        }
                                    }
                                    cx.notify();
                                })),
                        ),
                );
            }
        } else if state == RunState::Choice {
            let choices = runner.choices();
            let mut row = h_flex().gap(space::XS).flex_wrap();
            for ch in choices {
                let idx = ch.index;
                let label = if ch.text.trim().is_empty() {
                    format!("#{}", idx + 1)
                } else {
                    ch.text
                };
                row = row.child(
                    Button::new(("dlg-sim-ch", idx), label)
                        .compact()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(r) = this.graph.runner.as_mut() {
                                if let Err(e) = r.choose(idx) {
                                    this.graph.runner_error = Some(e.to_string());
                                }
                            }
                            cx.notify();
                        })),
                );
            }
            body = body.child(row);
        }

        let transcript = runner.transcript();
        if !transcript.is_empty() {
            let mut list = v_flex()
                .id("dlg-sim-transcript")
                .gap(px(2.))
                .max_h(px(88.))
                .overflow_y_scroll();
            for (i, ev) in transcript.iter().enumerate() {
                let text = match ev {
                    TranscriptEvent::Line { speaker, text, .. } if speaker.is_empty() => {
                        text.clone()
                    }
                    TranscriptEvent::Line { speaker, text, .. } => format!("{speaker}: {text}"),
                    TranscriptEvent::Choice { text, .. } => format!("> {text}"),
                };
                list = list.child(ListRow::new(("dlg-tr", i), text));
            }
            body = body.child(list);
        }

        let vars = runner.vars();
        if !vars.is_empty() {
            let readout = vars
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("  ");
            body = body.child(
                div()
                    .text_color(p.text_muted)
                    .child(format!("{}: {}", t!("Variáveis"), readout)),
            );
        }

        for prob in runner.problems() {
            body = body.child(Badge::new(prob.clone(), Tone::Warning));
        }
    }

    body.into_any_element()
}

pub fn render_inspector(
    app: &mut crate::TablenApp,
    cx: &mut Context<crate::TablenApp>,
) -> gpui::AnyElement {
    let doc = app.files.committed();
    let Some(idx) = app.graph.selected.filter(|&i| i < doc.dialogues.len()) else {
        return v_flex()
            .gap(space::XS)
            .child(section_label(t!("Inspetor"), cx))
            .child(ListRow::new("dlg-no-sel", t!("Selecione uma entrada")))
            .into_any_element();
    };
    let entry = &doc.dialogues[idx];
    let id_label = entry.id.clone();
    let effects = entry.effects.clone();
    let choices = entry.choices.clone();
    let has_choices = !choices.is_empty();
    let has_next = entry.next_id.is_some();

    let mut panel = v_flex()
        .gap(space::XS)
        .child(section_label(format!("{} · {id_label}", t!("Inspetor")), cx))
        .child(kit::text_input(&app.graph.speaker_input, cx))
        .child(kit::text_input(&app.graph.line_input, cx))
        .child(kit::text_input(&app.graph.cond_input, cx))
        .child(
            Button::new("dlg-apply-entry", t!("Aplicar"))
                .compact()
                .kind(ButtonKind::Primary)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let speaker = this.graph.speaker_input.read(cx).value().to_string();
                    let line = this.graph.line_input.read(cx).value().to_string();
                    let cond = this.graph.cond_input.read(cx).value().to_string();
                    let mut next = this.files.committed().clone();
                    let c1 = dialogue::set_field(&mut next, idx, EntryField::Speaker(speaker))
                        .unwrap_or(false);
                    let c2 = dialogue::set_field(&mut next, idx, EntryField::Line(line))
                        .unwrap_or(false);
                    let c3 = dialogue::set_field(
                        &mut next,
                        idx,
                        EntryField::Condition(if cond.trim().is_empty() {
                            None
                        } else {
                            Some(cond)
                        }),
                    )
                    .unwrap_or(false);
                    if c1 || c2 || c3 {
                        this.files.history_mut().push("edit-dialogue", Actor::Human, next);
                        this.checkpoint(window, cx);
                    }
                    cx.notify();
                })),
        );

    // Next link control (linear entries).
    panel = panel
        .child(section_label(t!("Próximo ID"), cx))
        .child(kit::text_input(&app.graph.next_input, cx))
        .child(
            h_flex()
                .gap(space::XS)
                .child(
                    Button::new("dlg-link-next", t!("Vincular"))
                        .compact()
                        .disabled(has_choices)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let target_id = this.graph.next_input.read(cx).value().to_string();
                            let mut next = this.files.committed().clone();
                            let res = if target_id.trim().is_empty() {
                                dialogue::unlink(&mut next, idx, EdgeKind::Next).map(|_| ())
                            } else if let Some(to) = dialogue::find_entry(&next, target_id.trim()) {
                                dialogue::link(&mut next, idx, EdgeKind::Next, to).map(|_| ())
                            } else {
                                Err(dialogue::EditError::EntryOutOfRange(idx))
                            };
                            if res.is_ok() {
                                this.files.history_mut().push("link-dialogue", Actor::Human, next);
                                this.checkpoint(window, cx);
                            }
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("dlg-unlink-next", t!("Desvincular"))
                        .compact()
                        .disabled(!has_next)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let mut next = this.files.committed().clone();
                            if dialogue::unlink(&mut next, idx, EdgeKind::Next).is_ok() {
                                this.files.history_mut().push("unlink-dialogue", Actor::Human, next);
                                this.checkpoint(window, cx);
                            }
                            cx.notify();
                        })),
                ),
        );

    // Effects editor.
    panel = panel.child(section_label(t!("Efeitos"), cx));
    for (ei, eff) in effects.iter().enumerate() {
        panel = panel.child(
            h_flex()
                .gap(space::XS)
                .child(div().flex_1().truncate().child(eff.clone()))
                .child(
                    Button::new(("dlg-rm-eff", ei), t!("Remover"))
                        .compact()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let mut next = this.files.committed().clone();
                            let mut list = next.dialogues[idx].effects.clone();
                            if ei < list.len() {
                                list.remove(ei);
                                let _ = dialogue::set_field(
                                    &mut next,
                                    idx,
                                    EntryField::Effects(list),
                                );
                                this.files.history_mut().push("edit-effects", Actor::Human, next);
                                this.checkpoint(window, cx);
                            }
                            cx.notify();
                        })),
                ),
        );
    }
    panel = panel
        .child(kit::text_input(&app.graph.effect_input, cx))
        .child(
            Button::new("dlg-add-eff", t!("Adicionar efeito"))
                .compact()
                .icon(IconName::Plus)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let eff = this.graph.effect_input.read(cx).value().to_string();
                    if eff.trim().is_empty() {
                        return;
                    }
                    let mut next = this.files.committed().clone();
                    let mut list = next.dialogues[idx].effects.clone();
                    list.push(eff);
                    if dialogue::set_field(&mut next, idx, EntryField::Effects(list))
                        .unwrap_or(false)
                    {
                        this.files.history_mut().push("add-effect", Actor::Human, next);
                        this.graph.effect_input.update(cx, |f, cx| f.set_value("", window, cx));
                        this.checkpoint(window, cx);
                    }
                    cx.notify();
                })),
        );

    // Choices editor.
    panel = panel.child(section_label(t!("Escolhas"), cx));
    for (ci, ch) in choices.iter().enumerate() {
        let target = ch.next_id.clone().unwrap_or_else(|| "—".to_owned());
        panel = panel.child(
            v_flex()
                .gap(px(2.))
                .child(
                    h_flex()
                        .gap(space::XS)
                        .child(
                            div()
                                .flex_1()
                                .truncate()
                                .child(format!("#{} {} → {target}", ci + 1, ch.text)),
                        )
                        .child(
                            Button::new(("dlg-link-ch", ci), t!("Vincular"))
                                .compact()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let tid =
                                        this.graph.choice_target_input.read(cx).value().to_string();
                                    let mut next = this.files.committed().clone();
                                    let res = if tid.trim().is_empty() {
                                        dialogue::unlink(&mut next, idx, EdgeKind::Choice(ci))
                                            .map(|_| ())
                                    } else if let Some(to) = dialogue::find_entry(&next, tid.trim())
                                    {
                                        dialogue::link(&mut next, idx, EdgeKind::Choice(ci), to)
                                            .map(|_| ())
                                    } else {
                                        Err(dialogue::EditError::ChoiceOutOfRange {
                                            entry: idx,
                                            choice: ci,
                                        })
                                    };
                                    if res.is_ok() {
                                        this.files.history_mut().push(
                                            "link-choice",
                                            Actor::Human,
                                            next,
                                        );
                                        this.checkpoint(window, cx);
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new(("dlg-rm-ch", ci), t!("Remover"))
                                .compact()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let mut next = this.files.committed().clone();
                                    if dialogue::remove_choice(&mut next, idx, ci).is_ok() {
                                        this.files.history_mut().push(
                                            "remove-choice",
                                            Actor::Human,
                                            next,
                                        );
                                        this.checkpoint(window, cx);
                                    }
                                    cx.notify();
                                })),
                        ),
                ),
        );
    }
    panel = panel
        .child(kit::text_input(&app.graph.choice_input, cx))
        .child(kit::text_input(&app.graph.choice_target_input, cx))
        .child(
            Button::new("dlg-add-ch", t!("Adicionar escolha"))
                .compact()
                .icon(IconName::Plus)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let text = this.graph.choice_input.read(cx).value().to_string();
                    let target = this.graph.choice_target_input.read(cx).value().to_string();
                    let label = if text.trim().is_empty() {
                        t!("Opção").to_owned()
                    } else {
                        text
                    };
                    let mut next = this.files.committed().clone();
                    if let Ok(ci) = dialogue::add_choice(&mut next, idx, &label) {
                        let _ = dialogue::set_choice_field(
                            &mut next,
                            idx,
                            ci,
                            ChoiceField::Text(label),
                        );
                        if let Some(to) = dialogue::find_entry(&next, target.trim()) {
                            let _ = dialogue::link(&mut next, idx, EdgeKind::Choice(ci), to);
                        }
                        this.files.history_mut().push("add-choice", Actor::Human, next);
                        this.graph.choice_input.update(cx, |f, cx| f.set_value("", window, cx));
                        this.checkpoint(window, cx);
                    }
                    cx.notify();
                })),
        )
        .child(
            Button::new("dlg-del-entry", SharedString::from(t!("Excluir entrada")))
                .compact()
                .kind(ButtonKind::Danger)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let mut next = this.files.committed().clone();
                    if dialogue::delete_entry(&mut next, idx).is_ok() {
                        this.graph.selected = None;
                        this.files.history_mut().push("delete-dialogue", Actor::Human, next);
                        this.checkpoint(window, cx);
                    }
                    cx.notify();
                })),
        );

    panel.into_any_element()
}
