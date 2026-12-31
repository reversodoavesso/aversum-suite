//! Tablen Codex: live balancing spreadsheets, narrative, dialogue and scripts.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

use std::collections::BTreeMap;

use apps::creative::{
    Header, property_row, recovery::{Draft, DraftApp},
    workspace_shell_full, DocApp, DocFiles, DocSession, Format,
};
use creative::{
    Actor, AppId, CodexDoc, History, StudioProject, compile_codex, dialogue, sheet,
    validate_dialogues,
};
use gpui::{ClipboardItem, InteractiveElement, StatefulInteractiveElement};
use kit::{Palette, Segmented, Tabs, tokens::radius};
use serde_json::Value;
use suite::prelude::*;

acts! {
    OpenProject { path: String },
    GetDoc,
    RenderPreview {
        #[serde(default)]
        max_size: Option<u32>,
        #[serde(default)]
        region: Option<apps::mcp_image::CropRegion>,
    },
    AddTable { name: String, columns: Vec<String> },
    AddColumn { table_index: usize, name: String },
    AddRow { table_index: usize, values: BTreeMap<String, Value> },
    RemoveRow { table_index: usize, row_index: usize },
    RemoveTable { table_index: usize },
    SortTable {
        table_index: usize,
        column_index: usize,
        #[serde(default)]
        descending: Option<bool>,
    },
    AddDialogue { id: String, speaker: String, line: String },
    UpdateDialogue {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        speaker: Option<String>,
        #[serde(default)]
        line: Option<String>,
        #[serde(default)]
        next_id: Option<String>,
        #[serde(default)]
        choices: Option<Vec<creative::bridge::DialogueChoice>>,
        #[serde(default)]
        condition: Option<String>,
        #[serde(default)]
        effects: Option<Vec<String>>,
        #[serde(default)]
        tags: Option<Vec<String>>,
        #[serde(default)]
        notes: Option<String>,
    },
    RemoveDialogue {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
    },
    SetCell { table: usize, row: usize, column: usize, text: String },
    Batch {
        ops: Vec<Value>,
        #[serde(default)]
        preview: Option<bool>,
    },
    Validate,
    SelectTab { index: usize },
    Export,
    Undo,
    Redo,
}

struct TablenApp {
    recovery: Draft,
    project: Option<StudioProject>,
    files: DocFiles<CodexDoc>,
    active_tab: usize,
    editing: Option<(usize, usize, usize)>,
    range_end: Option<(usize, usize, usize)>,
    sort_dir: sheet::SortDirection,
    input: Entity<InputState>,
    issues: Vec<String>,
    graph_issues: Vec<dialogue::DialogueIssue>,
    dlg_mode: usize,
    graph: graph::GraphState,
}

impl EventEmitter<Note> for TablenApp {}

mod graph;
mod ops;
mod workbook;

fn import_table(data: &[u8], delimiter: char) -> anyhow::Result<CodexDoc> {
    let text = std::str::from_utf8(data)?.trim_start_matches('\u{feff}');
    anyhow::ensure!(!text.trim().is_empty(), "{}", t!("Arquivo vazio."));
    let mut doc = CodexDoc::new("Codex");
    doc.tables.push(sheet::table_from_delimited("Sheet1", text, delimiter));
    Ok(doc)
}

fn export_table(doc: &CodexDoc, delimiter: char) -> anyhow::Result<Vec<u8>> {
    let table = doc.tables.first().ok_or_else(|| anyhow::anyhow!("{}", t!("Nenhuma tabela disponível.")))?;
    Ok(sheet::table_to_csv(table, delimiter).into_bytes())
}

impl DocApp for TablenApp {
    type Doc = CodexDoc;
    const APP: AppId = AppId::Tablen;

    const FORMATS: &'static [Format<Self::Doc>] = &[
        Format::json(m!("Documento"), "codex.json"),
        Format::export(m!("Exportar Codex"), "data.json", |doc| Ok(serde_json::to_vec_pretty(&compile_codex(doc))?)),
        Format::new(m!("Primeira tabela"), "csv", |doc| export_table(doc, ','), |data| import_table(data, ',')),
        Format::new(m!("Primeira tabela"), "tsv", |doc| export_table(doc, '\t'), |data| import_table(data, '\t')),
        Format::new(m!("Dados"), "xlsx", workbook::encode, workbook::decode),
        Format::new(m!("Diálogos"), "dialogue.txt",
            |doc| Ok(creative::dialogue::to_script(doc).into_bytes()),
            |data| {
                let mut doc = CodexDoc::new("Codex");
                doc.dialogues = creative::dialogue::parse_script(std::str::from_utf8(data)?)
                    .map_err(|errors| anyhow::anyhow!("{errors:?}"))?;
                Ok(doc)
            }),
        Format::export(m!("Diálogos"), "dialogue.json", |doc| Ok(serde_json::to_vec_pretty(&creative::dialogue::compile_dialogues(doc))?)),
        Format::export(m!("Diálogos"), "localisation.csv", |doc| Ok(creative::dialogue::localisation_csv(doc).into_bytes())),
    ];

    fn validate(doc: &Self::Doc) -> anyhow::Result<()> {
        for table in &doc.tables {
            anyhow::ensure!(!table.name.trim().is_empty(), "{}", t!("Formato inválido."));
            anyhow::ensure!(table.columns.iter().all(|c| !c.trim().is_empty()), "{}", t!("Formato inválido."));
        }
        let mut ids = std::collections::HashSet::new();
        for d in &doc.dialogues {
            anyhow::ensure!(!d.id.trim().is_empty() && ids.insert(&d.id), "{}", t!("Formato inválido."));
        }
        Ok(())
    }
    fn doc_open_history(&mut self, cx: &mut Context<Self>) { self.open_history_view(cx); }
    fn doc_recover_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.recover_latest_draft(window, cx); }
    fn doc_flush_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.checkpoint_now(window, cx); }

    fn doc_files(&mut self) -> &mut DocFiles<Self::Doc> { &mut self.files }
    fn blank(&mut self) -> Self::Doc { CodexDoc::new("Codex") }

    fn doc_replaced(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_view();
        self.checkpoint(window, cx);
    }
}

impl DraftApp for TablenApp {
    fn draft(&mut self) -> (&mut Draft, &mut History<Self::Doc>) {
        (&mut self.recovery, self.files.history_mut())
    }

    fn restored(&mut self, project: Option<StudioProject>, doc: Option<Self::Doc>) {
        self.project = project;
        self.files.replace(doc.unwrap_or_else(|| CodexDoc::new("Codex")), None);
        self.refresh_view();
    }

    fn refresh_view(&mut self) {
        self.editing = None;
        self.range_end = None;
        self.issues.clear();
        self.graph_issues.clear();
        self.active_tab = 0;
        self.graph.reset();
    }
}

impl TablenApp {
    fn selected_range(&self) -> Option<(usize, usize, usize, usize, usize)> {
        let (ti, r0, c0) = self.editing?;
        let (r1, c1) = self.range_end.filter(|e| e.0 == ti).map_or((r0, c0), |e| (e.1, e.2));
        Some((ti, r0.min(r1), c0.min(c1), r0.max(r1), c0.max(c1)))
    }

    fn range_label(top: usize, left: usize, bottom: usize, right: usize) -> String {
        let a = format!("{}{}", sheet::column_letters(left), top + 1);
        if top == bottom && left == right {
            a
        } else {
            format!("{a}:{}{}", sheet::column_letters(right), bottom + 1)
        }
    }
}

impl Part for TablenApp {
    type Act = Act;
    const INFO: Info = Info::app("tablen", "Tablen Codex", IconName::BookOpen, Group::Apps, 1140., 740.)
        .commands(&[
            Command::reaches("open-project", "Opens a studio.json project folder", m!("Abre uma pasta de projeto studio.json.")).with(r#"{"path":"C:/games/demo"}"#),
            Command::read("get-doc", "Returns all tables, rows, columns and full branching dialogue entries").private(),
            Command::read("render-preview", "Renders the dialogue graph or table overview as an in-memory PNG preview image").with(r#"{"max_size":768}"#).private(),
            Command::change("add-table", "Adds a balancing data table").with(r#"{"name":"items","columns":["id","price","total"]}"#),
            Command::change("add-column", "Appends a column to an existing table").with(r#"{"table_index":0,"name":"rarity"}"#),
            Command::change("add-row", "Appends a row to a balancing table").with(r#"{"table_index":0,"values":{"id":"rope","price":10,"total":"=price * 2"}}"#),
            Command::change("remove-row", "Removes a row from a table by index (undoable)").with(r#"{"table_index":0,"row_index":0}"#),
            Command::change("remove-table", "Removes a table by index (undoable)").with(r#"{"table_index":0}"#),
            Command::change("sort-table", "Sorts a table by column index").with(r#"{"table_index":0,"column_index":0,"descending":false}"#),
            Command::change("add-dialogue", "Adds a narrative dialogue entry").with(r#"{"id":"d01","speaker":"Captain","line":"Ready."}"#),
            Command::change("update-dialogue", "Updates speaker, line, next_id, choices, condition, effects, tags or notes on a dialogue entry").with(r#"{"id":"d01","next_id":"d02","choices":[{"text":"Yes","next_id":"d02"}]}"#),
            Command::change("remove-dialogue", "Removes a dialogue entry by index or id (undoable)").with(r#"{"id":"d01"}"#),
            Command::change("set-cell", "Updates a zero-based cell with a value or formula").with(r#"{"table":0,"row":0,"column":0,"text":"12"}"#),
            Command::change("batch", "Atomically applies multiple table and dialogue ops in one undo step").with(r#"{"ops":[{"op":"add-dialogue","id":"d01","speaker":"Hero","line":"Hi."}],"preview":true}"#).private(),
            Command::read("validate", "Validates dialogue links and duplicate IDs").private(),
            Command::read("select-tab", "Switches active Codex tab").with(r#"{"index":0}"#),
            Command::read("export", "Exports Gravora Engine codex JSON with evaluated formulas").private(),
            Command::change("undo", "Undoes the last edit"),
            Command::change("redo", "Redoes the last undone edit"),
        ])
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            recovery: Draft::default(),
            project: None,
            files: DocFiles::of(DocSession::with_depth(CodexDoc::new("Codex"), 63)),
            active_tab: 0,
            editing: None,
            range_end: None,
            sort_dir: sheet::SortDirection::Ascending,
            input: text_field(t!("Valor"), window, cx),
            issues: Vec::new(),
            graph_issues: Vec::new(),
            dlg_mode: 0,
            graph: graph::GraphState::new(window, cx),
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
        let Act::RenderPreview { max_size, region } = act else { return None };
        if !self.recovery.ready() { return None; }
        let doc = self.files.committed().clone();
        let args = ops::PreviewArgs { max_size, region };
        Some(Box::new(move || ops::render_preview_value(&doc, &args).map_err(Refusal::Failed)))
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        if !self.recovery.ready() && !matches!(&act, Act::OpenProject { .. }) { return Err(Refusal::Failed(t!("Abrindo").into())); }
        match act {
            Act::OpenProject { path } => return self.restore(Some(path.into()), cx),
            Act::GetDoc => return Ok(ops::doc_summary(self.files.committed(), self.active_tab)),
            Act::RenderPreview { .. } => return Err(Refusal::Failed("preview requires a background request".into())),
            Act::AddTable { name, columns } => {
                let mut next = self.files.committed().clone();
                next.add_table(name, columns);
                self.active_tab = 0;
                self.files.history_mut().push("add-table", Actor::Human, next);
            }
            Act::AddColumn { table_index, name } => {
                let mut next = self.files.committed().clone();
                let step = serde_json::json!({ "op": "add-column", "table_index": table_index, "name": name });
                ops::apply_step(&mut next, &step).map_err(Refusal::Wrong)?;
                self.files.history_mut().push("add-column", Actor::Human, next);
            }
            Act::AddRow { table_index, values } => {
                let mut next = self.files.committed().clone();
                let Some(t) = next.tables.get_mut(table_index) else {
                    return Err(Refusal::Failed("table not found".into()));
                };
                t.rows.push(values);
                self.files.history_mut().push("add-row", Actor::Human, next);
            }
            Act::RemoveRow { table_index, row_index } => {
                let mut next = self.files.committed().clone();
                let step = serde_json::json!({ "op": "remove-row", "table_index": table_index, "row_index": row_index });
                ops::apply_step(&mut next, &step).map_err(Refusal::Wrong)?;
                self.files.history_mut().push("remove-row", Actor::Human, next);
            }
            Act::RemoveTable { table_index } => {
                let mut next = self.files.committed().clone();
                let step = serde_json::json!({ "op": "remove-table", "table_index": table_index });
                ops::apply_step(&mut next, &step).map_err(Refusal::Wrong)?;
                self.files.history_mut().push("remove-table", Actor::Human, next);
            }
            Act::SortTable { table_index, column_index, descending } => {
                let mut next = self.files.committed().clone();
                let step = serde_json::json!({ "op": "sort-table", "table_index": table_index, "column_index": column_index, "descending": descending.unwrap_or(false) });
                ops::apply_step(&mut next, &step).map_err(Refusal::Wrong)?;
                self.files.history_mut().push("sort-table", Actor::Human, next);
            }
            Act::AddDialogue { id, speaker, line } => {
                let mut next = self.files.committed().clone();
                self.active_tab = 1;
                next.add_dialogue(id, speaker, line, None);
                self.files.history_mut().push("add-dialogue", Actor::Human, next);
            }
            Act::UpdateDialogue { index, id, speaker, line, next_id, choices, condition, effects, tags, notes } => {
                let mut next = self.files.committed().clone();
                let di = ops::resolve_dialogue(&next, index, id.as_deref()).map_err(Refusal::Wrong)?;
                let entry = &mut next.dialogues[di];
                if let Some(s) = speaker { entry.speaker = s; }
                if let Some(l) = line { entry.line = l; }
                if let Some(n) = next_id { entry.next_id = (!n.trim().is_empty()).then_some(n); }
                if let Some(c) = choices { entry.choices = c; }
                if let Some(c) = condition { entry.condition = (!c.trim().is_empty()).then_some(c); }
                if let Some(e) = effects { entry.effects = e; }
                if let Some(t) = tags { entry.tags = t; }
                if let Some(n) = notes { entry.notes = n; }
                self.active_tab = 1;
                self.files.history_mut().push("update-dialogue", Actor::Human, next);
            }
            Act::RemoveDialogue { index, id } => {
                let mut next = self.files.committed().clone();
                let di = ops::resolve_dialogue(&next, index, id.as_deref()).map_err(Refusal::Wrong)?;
                next.dialogues.remove(di);
                self.files.history_mut().push("remove-dialogue", Actor::Human, next);
            }
            Act::SetCell { table, row, column, text } => {
                let mut next = self.files.committed().clone();
                let target = next.tables.get_mut(table).ok_or_else(|| Refusal::Wrong("table not found".into()))?;
                sheet::set_cell_input(target, row, column, &text).map_err(|e| Refusal::Wrong(e.to_string()))?;
                self.files.history_mut().push("set-cell", Actor::Human, next);
                self.editing = None;
                self.range_end = None;
            }
            Act::Batch { ops: steps, preview } => {
                let next = ops::run_atomic_batch(self.files.committed(), &steps).map_err(|e| Refusal::Wrong(format!("batch not applied: {e}")))?;
                let changed = next != *self.files.committed();
                let reply = apps::mcp_image::batch_reply(steps.len(), changed, preview, || {
                    ops::render_preview_value(&next, &ops::PreviewArgs::default())
                }).map_err(Refusal::Failed)?;
                if changed {
                    self.editing = None;
                    self.range_end = None;
                    self.files.history_mut().push("batch", Actor::Human, next);
                    self.checkpoint(window, cx);
                }
                return Ok(reply);
            }
            Act::Validate => {
                self.active_tab = 2;
                self.issues = validate_dialogues(self.files.committed());
                self.graph_issues = dialogue::validate_graph(self.files.committed());
                return Ok(serde_json::json!({ "issues": self.issues }));
            }
            Act::SelectTab { index } => {
                self.active_tab = index.min(2);
                if self.active_tab == 2 {
                    self.graph_issues = dialogue::validate_graph(self.files.committed());
                } else if self.active_tab == 1 {
                    let doc = self.files.committed().clone();
                    self.graph.fit(&doc);
                }
            }
            Act::Export => {
                return Ok(compile_codex(self.files.committed()));
            }
            Act::Undo => { self.editing = None; self.range_end = None; let _ = self.files.undo(); }
            Act::Redo => { self.editing = None; self.range_end = None; let _ = self.files.redo(); }
        }
        self.checkpoint(window, cx);
        done()
    }
}

impl Render for TablenApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(state) = self.recovery.opening(cx) { return state; }
        let project_label = self.project.as_ref().map(|p| p.manifest.name.as_str()).unwrap_or(t!("Sem projeto"));
        let dirty = self.project.as_ref().map_or(0, StudioProject::dirty_count);
        let header = Header::new(AppId::Tablen).files(&self.files).project(Some(project_label.to_owned())).pending(dirty).render(cx);
        let header = self.version_header(header, cx);
        let doc = self.files.committed().clone();
        let active_range = self.selected_range();
        let p = Palette::get(cx);

        let left = v_flex()
            .p(space::SM)
            .gap(space::XS)
            .child(section_label(t!("Tabelas"), cx))
            .children(doc.tables.iter().enumerate().map(|(i, tb)| {
                ListRow::new(("tb", i), tb.name.clone()).subtitle(format!("{} × {}", tb.rows.len(), tb.columns.len()))
            }))
            .child(section_label(t!("Diálogos"), cx))
            .children(doc.dialogues.iter().enumerate().map(|(i, d)| {
                ListRow::new(("dl", i), format!("{}: {}", d.speaker, d.id))
            }))
            .into_any_element();

        let tabs = Tabs::new("tb-tabs", self.active_tab)
            .tab(t!("Tabelas"))
            .tab(t!("Diálogos"))
            .tab(t!("Validação"))
            .on_select(kit::adapt(cx.listener(|this, idx: &usize, window, cx| {
                this.send(Act::SelectTab { index: *idx }, window, cx);
            })));

        let mut status_range = String::new();
        let mut graph_issues_count = self.graph_issues.len();

        let canvas = v_flex()
            .size_full()
            .p(space::MD)
            .gap(space::MD)
            .child(tabs)
            .child(
                h_flex()
                    .gap(space::XS)
                    .flex_wrap()
                    .child(Button::new("add-tbl", t!("Nova tabela")).icon(IconName::Plus).on_click(press(cx, Act::AddTable { name: format!("table_{}", doc.tables.len() + 1), columns: vec!["base".into(), "mult".into(), "total".into()] })))
                    .child(Button::new("add-dlg", t!("Novo diálogo")).on_click(press(cx, Act::AddDialogue { id: format!("d{:02}", doc.dialogues.len() + 1), speaker: "NPC".into(), line: t!("Olá.").to_owned() })))
                    .child(Button::new("val", t!("Validar")).on_click(press(cx, Act::Validate)))
                    .child(Button::new("undo", t!("Desfazer")).disabled(!self.files.can_undo()).on_click(press(cx, Act::Undo)))
                    .child(Button::new("redo", t!("Refazer")).disabled(!self.files.can_redo()).on_click(press(cx, Act::Redo)))
                    .child(Button::new("imp-xlsx", t!("Importar XLSX")).compact().on_click(cx.listener(|this, _, window, cx| this.doc_import(4, window, cx))))
                    .child(Button::new("exp-xlsx", t!("Exportar XLSX")).compact().on_click(cx.listener(|this, _, window, cx| this.doc_export(4, window, cx))))
                    .child(Button::new("imp-csv", t!("Importar CSV")).compact().on_click(cx.listener(|this, _, window, cx| this.doc_import(2, window, cx))))
                    .child(Button::new("exp-csv", t!("Exportar CSV")).compact().on_click(cx.listener(|this, _, window, cx| this.doc_export(2, window, cx))))
                    .child(Button::new("exp", t!("Exportar Codex")).kind(ButtonKind::Primary).on_click(cx.listener(|this, _, window, cx| this.doc_export(1, window, cx)))),
            )
            .when(self.active_tab == 0, |d| {
                let values = sheet::evaluate(&doc);
                let mut range_bar = h_flex().gap(space::XS).items_center();
                if let Some((ti, top, left, bottom, right)) = active_range.filter(|&(ti, ..)| ti < values.tables.len()) {
                    let rlabel = Self::range_label(top, left, bottom, right);
                    let stats = sheet::selection_stats(&values.tables[ti], top, left, bottom, right);
                    status_range = format!(
                        " · {rlabel} · {}: {} · {}: {}",
                        t!("Soma"),
                        sheet::format_number(stats.sum),
                        t!("Contagem"),
                        stats.count
                    );
                    let copy_text = sheet::copy_values(
                        &values.tables[ti],
                        top,
                        left,
                        bottom - top + 1,
                        right - left + 1,
                    );
                    range_bar = range_bar
                        .child(Badge::new(rlabel, Tone::Accent))
                        .child(
                            Button::new("rng-clear", t!("Limpar"))
                                .compact()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let mut next = this.files.committed().clone();
                                    if let Some(tb) = next.tables.get_mut(ti) {
                                        let mut changed = false;
                                        for r in top..=bottom {
                                            for c in left..=right {
                                                changed |= sheet::set_cell(tb, r, c, Value::Null).unwrap_or(false);
                                            }
                                        }
                                        if changed {
                                            this.files.history_mut().push("clear-range", Actor::Human, next);
                                            this.checkpoint(window, cx);
                                        }
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("rng-fill", t!("Preencher abaixo"))
                                .compact()
                                .disabled(bottom <= top)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let mut next = this.files.committed().clone();
                                    if let Some(tb) = next.tables.get_mut(ti) {
                                        if sheet::fill_down(tb, top, left, bottom, right).unwrap_or(0) > 0 {
                                            this.files.history_mut().push("fill-down", Actor::Human, next);
                                            this.checkpoint(window, cx);
                                        }
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("rng-copy", t!("Copiar"))
                                .compact()
                                .icon(IconName::Copy)
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                                })),
                        );
                }

                let mut grid = v_flex().gap(space::SM).id("sheet").flex_1().min_h_0().overflow_scroll();
                for (ti, table) in doc.tables.iter().enumerate() {
                    let sel_row = active_range.filter(|r| r.0 == ti).map(|r| r.1).unwrap_or(table.rows.len().saturating_sub(1));
                    let sel_col = active_range.filter(|r| r.0 == ti).map(|r| r.2).unwrap_or(table.columns.len().saturating_sub(1));
                    let has_rows = !table.rows.is_empty();
                    let has_cols = !table.columns.is_empty();
                    let sort_dir = self.sort_dir;

                    grid = grid.child(
                        h_flex()
                            .gap(space::XS)
                            .flex_wrap()
                            .child(section_label(table.name.clone(), cx))
                            .child(
                                Button::new(("add-row", ti), t!("Adicionar"))
                                    .compact()
                                    .icon(IconName::Plus)
                                    .on_click(press(cx, Act::AddRow { table_index: ti, values: BTreeMap::new() })),
                            )
                            .child(
                                Button::new(("ins-row", ti), t!("Inserir linha"))
                                    .compact()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let mut next = this.files.committed().clone();
                                        let at = sel_row.min(next.tables.get(ti).map_or(0, |t| t.rows.len()));
                                        if sheet::insert_row(&mut next, ti, at).is_ok() {
                                            this.files.history_mut().push("insert-row", Actor::Human, next);
                                            this.checkpoint(window, cx);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(("dup-row", ti), t!("Duplicar linha"))
                                    .compact()
                                    .disabled(!has_rows)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let mut next = this.files.committed().clone();
                                        if sheet::duplicate_row(&mut next, ti, sel_row).is_ok() {
                                            this.files.history_mut().push("duplicate-row", Actor::Human, next);
                                            this.checkpoint(window, cx);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(("del-row", ti), t!("Remover linha"))
                                    .compact()
                                    .disabled(!has_rows)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let mut next = this.files.committed().clone();
                                        if sheet::delete_row(&mut next, ti, sel_row).is_ok() {
                                            this.editing = None;
                                            this.range_end = None;
                                            this.files.history_mut().push("delete-row", Actor::Human, next);
                                            this.checkpoint(window, cx);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(("add-col", ti), t!("Nova coluna"))
                                    .compact()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let mut next = this.files.committed().clone();
                                        if let Some(tb) = next.tables.get(ti) {
                                            let at = tb.columns.len();
                                            let name = sheet::unique_column_name(tb, "col");
                                            if sheet::insert_column(&mut next, ti, at, &name).is_ok() {
                                                this.files.history_mut().push("insert-column", Actor::Human, next);
                                                this.checkpoint(window, cx);
                                            }
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(("del-col", ti), t!("Remover coluna"))
                                    .compact()
                                    .disabled(!has_cols)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let mut next = this.files.committed().clone();
                                        if sheet::delete_column(&mut next, ti, sel_col).is_ok() {
                                            this.editing = None;
                                            this.range_end = None;
                                            this.files.history_mut().push("delete-column", Actor::Human, next);
                                            this.checkpoint(window, cx);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(("sort-col", ti), t!("Ordenar"))
                                    .compact()
                                    .disabled(!has_rows || !has_cols)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let mut next = this.files.committed().clone();
                                        if sheet::sort_rows(&mut next, ti, sel_col, sort_dir).is_ok() {
                                            this.sort_dir = match sort_dir {
                                                sheet::SortDirection::Ascending => sheet::SortDirection::Descending,
                                                sheet::SortDirection::Descending => sheet::SortDirection::Ascending,
                                            };
                                            this.files.history_mut().push("sort-rows", Actor::Human, next);
                                            this.checkpoint(window, cx);
                                        }
                                        cx.notify();
                                    })),
                            ),
                    );
                    let mut headings = h_flex().gap(space::XS).child(div().w(px(32.)));
                    for (ci, name) in table.columns.iter().enumerate() {
                        headings = headings.child(
                            div()
                                .w(px(112.))
                                .flex_shrink_0()
                                .truncate()
                                .child(format!("{} · {name}", sheet::column_letters(ci))),
                        );
                    }
                    grid = grid.child(headings);
                    for ri in 0..table.rows.len() {
                        let mut row = h_flex().gap(space::XS).child(div().w(px(32.)).child((ri + 1).to_string()));
                        for ci in 0..table.columns.len() {
                            let text = values.tables[ti].text(ri, ci);
                            let id = SharedString::from(format!("cell-{ti}-{ri}-{ci}"));
                            let in_range = active_range.is_some_and(|(rt, top, left, bottom, right)| {
                                rt == ti && ri >= top && ri <= bottom && ci >= left && ci <= right
                            });
                            let button = Button::new(id, if text.is_empty() { "—".to_owned() } else { text })
                                .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                                    if ev.modifiers().shift && this.editing.is_some_and(|e| e.0 == ti) {
                                        this.range_end = Some((ti, ri, ci));
                                    } else {
                                        let raw = sheet::cell_text(&this.files.history().current().tables[ti], ri, ci);
                                        this.input.update(cx, |field, cx| field.set_value(raw, window, cx));
                                        this.editing = Some((ti, ri, ci));
                                        this.range_end = None;
                                    }
                                    cx.notify();
                                }));
                            row = row.child(
                                div()
                                    .w(px(112.))
                                    .flex_shrink_0()
                                    .rounded(radius::SMALL)
                                    .when(in_range, |d| d.bg(p.selected).border_1().border_color(p.accent))
                                    .child(button),
                            );
                        }
                        grid = grid.child(row);
                    }
                }
                d.when(active_range.is_some(), |d| d.child(range_bar)).child(grid)
            })
            .when(self.active_tab == 1, |d| {
                let toggle = h_flex()
                    .gap(space::SM)
                    .child(
                        Segmented::new("tb-dlg-mode", [t!("Lista"), t!("Grafo")], self.dlg_mode)
                            .on_select(kit::adapt(cx.listener(|this, idx: &usize, _, cx| {
                                this.dlg_mode = *idx;
                                if *idx == 1 {
                                    let doc = this.files.committed().clone();
                                    this.graph.fit(&doc);
                                }
                                cx.notify();
                            }))),
                    );
                if self.dlg_mode == 0 {
                    d.child(toggle)
                        .child(
                            v_flex()
                                .id("dlg-list")
                                .flex_1()
                                .min_h_0()
                                .gap(space::XS)
                                .overflow_y_scroll()
                                .children(doc.dialogues.iter().enumerate().map(|(i, dl)| {
                                    ListRow::new(("dlg-view", i), format!("{} ({})", dl.speaker, dl.id))
                                        .subtitle(dl.line.clone())
                                        .selected(self.graph.selected == Some(i))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.graph.selected = Some(i);
                                            let doc = this.files.committed().clone();
                                            this.graph.sync_inputs(&doc, window, cx);
                                            cx.notify();
                                        }))
                                })),
                        )
                        .child(graph::render_simulator(self, cx))
                } else {
                    d.child(toggle).child(graph::render_graph_view(self, cx))
                }
            })
            .when(self.active_tab == 2, |d| {
                let gi = dialogue::validate_graph(&doc);
                let stats = dialogue::statistics(&doc);
                graph_issues_count = gi.len();
                let stats_bar = h_flex()
                    .gap(space::XS)
                    .flex_wrap()
                    .child(Badge::new(format!("{}: {}", t!("Entradas"), stats.entries), Tone::Neutral))
                    .child(Badge::new(format!("{}: {}", t!("Ramificações"), stats.branching_entries), Tone::Accent))
                    .child(Badge::new(format!("{}: {}", t!("Escolhas"), stats.choices), Tone::Warning))
                    .child(Badge::new(format!("{}: {}", t!("Palavras"), stats.words + stats.choice_words), Tone::Neutral))
                    .child(Badge::new(format!("{}: {}", t!("Personagens"), stats.speakers.len()), Tone::Success));
                d.child(stats_bar)
                    .when(gi.is_empty(), |d| d.child(Badge::new(t!("Sem erros"), Tone::Success)))
                    .child(
                        v_flex()
                            .id("val-list")
                            .flex_1()
                            .min_h_0()
                            .gap(space::XS)
                            .overflow_y_scroll()
                            .children(gi.into_iter().enumerate().map(|(i, issue)| {
                                let (sev_label, sev_tone) = match issue.severity {
                                    dialogue::Severity::Error => (t!("Erro"), Tone::Danger),
                                    dialogue::Severity::Warning => (t!("Aviso"), Tone::Warning),
                                    dialogue::Severity::Info => (t!("Dica"), Tone::Neutral),
                                };
                                let entry_idx = issue.entry_index;
                                h_flex()
                                    .gap(space::XS)
                                    .items_center()
                                    .child(Badge::new(sev_label, sev_tone))
                                    .child(Badge::new(issue.code.as_str(), Tone::Neutral))
                                    .child(
                                        div().flex_1().min_w_0().child(
                                            ListRow::new(("iss", i), issue.message)
                                                .subtitle(issue.entry_id)
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.active_tab = 1;
                                                    this.dlg_mode = 1;
                                                    this.graph.selected = Some(entry_idx);
                                                    let doc = this.files.committed().clone();
                                                    this.graph.sync_inputs(&doc, window, cx);
                                                    this.graph.fit(&doc);
                                                    cx.notify();
                                                })),
                                        ),
                                    )
                            })),
                    )
            })
            .into_any_element();

        let right = v_flex()
            .id("tb-right")
            .p(space::SM)
            .gap(space::SM)
            .overflow_y_scroll()
            .when_some(self.editing.filter(|_| self.active_tab == 0), |d, (table, row, column)| {
                let column_name = &doc.tables[table].columns[column];
                d.child(section_label(format!("{} · {}", column_name, row + 1), cx))
                    .child(kit::text_input(&self.input, cx))
                    .child(Button::new("apply-cell", t!("Aplicar")).kind(ButtonKind::Primary)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let text = this.input.read(cx).value().to_string();
                            this.send(Act::SetCell { table, row, column, text }, window, cx);
                        })))
            })
            .children((self.active_tab == 1).then(|| graph::render_inspector(self, cx)))
            .child(section_label(t!("Resumo"), cx))
            .child(property_row("tb-cnt", t!("Tabelas"), format!("{}", doc.tables.len()), cx))
            .child(property_row("tb-dl", t!("Diálogos"), format!("{}", doc.dialogues.len()), cx))
            .child(property_row("tb-is", t!("Alertas"), format!("{graph_issues_count}"), cx))
            .into_any_element();

        let status = format!("{} {} · {} {}{status_range}", doc.tables.len(), t!("Tabelas"), doc.dialogues.len(), t!("Diálogos"));
        let content = workspace_shell_full(AppId::Tablen, header, left, canvas, right, status, cx);
        self.document_window(content, Act::Undo, Act::Redo, window, cx)
    }
}

fn main() {
    suite::run::<TablenApp>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_file_round_trip() {
        let doc = CodexDoc::new("Codex");
        let format = &TablenApp::FORMATS[0];
        let bytes = format.encode.unwrap()(&doc).unwrap();
        assert_eq!(format.decode.unwrap()(&bytes).unwrap(), doc);
        assert!(format.decode.unwrap()(b"{").is_err());
    }

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<TablenApp>().check)().unwrap();
    }
}
