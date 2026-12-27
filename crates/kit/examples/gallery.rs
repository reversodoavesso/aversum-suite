//! Every control in one window: `cargo run -p kit --example gallery`.
#![cfg_attr(windows, windows_subsystem = "windows")]

use gpui::{
    AppContext, Context, Entity, IntoElement, InteractiveElement, ParentElement, Render, StatefulInteractiveElement,
    Styled, Subscription, Window, div, px, size,
};
use kit::{
    Activity, Badge, Banner, Button, ButtonKind, Calendar, CalendarNames, Checkbox, Chips, Column, ContextMenu, Date, Dialog,
    Disclosure, Field, FluentBuilder as _, Icon, IconButton, IconName, InputState, Keypad, Link, ListRow, MenuButton, MenuItem,
    CropBox, PadKey, Palette, Piece, Pieces, Popover, Portion, Portions, Progress, RadioGroup, Segmented, Select, SettingRow, Slider, Spinner, Split, Stepper, Swatches,
    Glance, History, NoticeCard, Switch, Table, Tabs, Tile, Toasts, Tone, Waveform, WindowCard, adapt, card, divider, empty_state, figure, frame, h_flex, key_hint, labels, search_field, setting_group,
    section_label, skeleton, status_bar, style, text_field, text_input, tokens::{icon, space, typography}, toolbar, v_flex,
};

const PAGES: [(&str, IconName); 8] = [
    ("Controls", IconName::SlidersHorizontal), ("Lists", IconName::List), ("Icons", IconName::Sparkles),
    ("Forms", IconName::Pencil), ("Menus", IconName::Settings2), ("Layout", IconName::House), ("Feedback", IconName::Bell),
    ("Look", IconName::Palette),
];

const TODAY: Date = Date { year: 2026, month: 12, day: 25 };
const PLACES: [&str; 5] = ["Desktop", "Documents", "Downloads", "Music", "Pictures"];
const TREE: [(&str, usize, bool); 4] = [("Projects", 0, true), ("Suite", 1, true), ("Notes", 2, false), ("Music", 0, false)];

const FILES: [(&str, &str, IconName); 7] = [
    ("Projects", "12 items", IconName::Folder),
    ("Pictures", "348 items", IconName::Folder),
    ("proposal.pdf", "1.2 MB, yesterday", IconName::FileText),
    ("cover.png", "840 KB, Monday", IconName::FileImage),
    ("budget.xlsx", "96 KB, 12 Dec", IconName::FileSpreadsheet),
    ("interview.mp3", "18 MB, 3 Dec", IconName::FileMusic),
    ("backup.zip", "2.4 GB, 28 Nov", IconName::FileArchive),
];

#[rustfmt::skip]
const ICONS: [IconName; 40] = [
    IconName::House, IconName::Folder, IconName::FolderOpen, IconName::File, IconName::HardDrive, IconName::Search,
    IconName::Settings2, IconName::SlidersHorizontal, IconName::Star, IconName::Tag, IconName::Clock, IconName::Calendar,
    IconName::Copy, IconName::Scissors, IconName::ClipboardPaste, IconName::Pencil, IconName::Trash, IconName::Undo2,
    IconName::Redo2, IconName::RefreshCw, IconName::Download, IconName::Upload, IconName::Share2, IconName::Link,
    IconName::Eye, IconName::Lock, IconName::ShieldCheck, IconName::Bell, IconName::Wifi, IconName::Bluetooth,
    IconName::Volume2, IconName::Sun, IconName::Moon, IconName::Palette, IconName::Terminal, IconName::Code,
    IconName::Music, IconName::Image, IconName::Video, IconName::Zap,
];

struct Gallery {
    page: usize,
    view: usize,
    wrap: bool,
    sync: bool,
    clicks: usize,
    chosen: usize,
    search: Entity<InputState>,
    name: Entity<InputState>,
    toasts: Entity<Toasts>,
    parts: [bool; 3],
    keep: usize,
    place: Option<usize>,
    count: i64,
    accent: usize,
    date: Date,
    asking: Option<u8>,
    last: String,
    tabs: Vec<usize>,
    tab: usize,
    side: gpui::Pixels,
    crop: kit::CropPart,
    heard: f32,
    more: bool,
    closed: [bool; 2],
    order: (usize, bool),
    process: Option<usize>,
    offline: bool,
    look: Entity<kit::LookPanel>,
    _search: [Subscription; 2],
}

impl Gallery {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = text_field("Filter files", window, cx);
        let name = text_field("Name", window, cx);
        let _search = [cx.observe(&search, |_, _, cx| cx.notify()), cx.observe(&name, |_, _, cx| cx.notify())];
        // A second argument, "light" or "dark", is for pictures of the mode Windows is not in.
        if let Some(mode) = std::env::args().nth(2) {
            let mode = if mode == "light" { gpui::WindowAppearance::Light } else { gpui::WindowAppearance::Dark };
            window.on_next_frame(move |_, cx| Palette::follow(mode, cx));
        }
        let page = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(0).min(PAGES.len() - 1);
        Self {
            page, view: 0, wrap: true, sync: false, clicks: 0, chosen: 0, search, name, toasts: cx.new(|_| Toasts::new("Close")),
            parts: [true, false, false], keep: 0, place: None, count: 14, accent: 0, date: TODAY, asking: None,
            last: "Nothing chosen yet".into(), tabs: vec![1, 2, 3], tab: 0, side: px(200.), crop: [0.2, 0.1, 0.8, 0.9], heard: 0.4, more: true, closed: [false; 2],
            order: (1, true), process: Some(2), offline: true, look: cx.new(|cx| kit::LookPanel::new(window, cx)), _search,
        }
    }

    fn controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let press = |this: &mut Self, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
            this.clicks += 1;
            cx.notify();
        };
        v_flex()
            .gap(space::LG)
            .child(
                card(cx)
                    .child(typography::LABEL.apply(div()).child("Buttons"))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap(space::SM)
                            .child(Button::new("save", "Save changes").kind(ButtonKind::Primary).icon(IconName::Save).on_click(cx.listener(press)))
                            .child(Button::new("open", "Open folder").icon(IconName::FolderOpen).on_click(cx.listener(press)))
                            .child(Button::new("later", "Not now").kind(ButtonKind::Ghost).on_click(cx.listener(press)))
                            .child(Button::new("delete", "Delete").kind(ButtonKind::Danger).icon(IconName::Trash).on_click(cx.listener(press)))
                            .child(Button::new("off", "Unavailable").disabled(true)),
                    )
                    .child(
                        h_flex()
                            .gap(space::XS)
                            .child(IconButton::new("refresh", IconName::RefreshCw, "Refresh").on_click(cx.listener(press)))
                            .child(IconButton::new("star", IconName::Star, "Favorite").selected(self.clicks % 2 == 1).on_click(cx.listener(press)))
                            .child(IconButton::new("redo", IconName::Redo2, "Redo").disabled(true))
                            .child(typography::CAPTION.apply(div()).ml(space::SM).text_color(Palette::get(cx).text_muted).child(format!("Pressed {} times", self.clicks))),
                    )
                    .child(
                        h_flex().gap(space::XS)
                            .child(Tile::icon("tile-front", "Files, in front", IconName::File).activity(Activity::Front))
                            .child(Tile::icon("tile-open", "Music, 3 new", IconName::Music).activity(Activity::Open).count(3))
                            .child(Tile::icon("tile-asks", "Chat, wants attention", IconName::MessageCircle).activity(Activity::Open).asking(true))
                            .child(Tile::icon("tile-idle", "Search", IconName::Search))
                            .child(Tile::icon("tile-named", "Report", IconName::FileText).activity(Activity::Open).text("Report", px(120.))),
                    )
                    .child(
                        h_flex().gap(space::MD)
                            .child(div().w(px(224.)).h(px(176.)).child(window_card("card-chosen", "Report, chosen", IconName::FileText).selected(true)))
                            .child(div().w(px(224.)).h(px(176.)).child(window_card("card-idle", "Music", IconName::Music))),
                    )
                    .child(h_flex().gap(space::MD)
                        .child(div().w(px(248.)).h(px(52.)).child(Glance::new(IconName::Volume2, "Volume").level(0.62).detail("62%")))
                        .child(div().w(px(248.)).h(px(52.)).child(Glance::new(IconName::Music, "Blue in Green").detail("Bill Evans"))))
                    .child(div().w(px(360.)).child(NoticeCard::new("notice", "Backup finished", "128 files were copied to the external drive.", "5 min").on_click(|_, _| {}).on_dismiss("Dismiss", |_, _| {}))),
            )
            .child(
                card(cx)
                    .child(typography::LABEL.apply(div()).child("Settings"))
                    .child(Switch::new("wrap", "Wrap long names", self.wrap).on_change(cx.listener(|this, on: &bool, _, cx| {
                        this.wrap = *on;
                        cx.notify();
                    }).adapt()))
                    .child(divider(cx))
                    .child(Switch::new("sync", "Keep running in the background", self.sync).on_change(cx.listener(|this, on: &bool, _, cx| {
                        this.sync = *on;
                        cx.notify();
                    }).adapt()))
                    .child(divider(cx))
                    .child(
                        h_flex()
                            .justify_between()
                            .child(typography::BODY.apply(div()).child("View"))
                            .child(Segmented::new("view", ["List", "Grid", "Columns"], self.view).on_select(cx.listener(|this, i: &usize, _, cx| {
                                this.view = *i;
                                cx.notify();
                            }).adapt())),
                    ),
            )
            .child(
                card(cx)
                    .child(typography::LABEL.apply(div()).child("Status"))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap(space::SM)
                            .child(Badge::new("Draft", Tone::Neutral))
                            .child(Badge::new("New", Tone::Accent))
                            .child(Badge::new("Synced", Tone::Success))
                            .child(Badge::new("Low space", Tone::Warning))
                            .child(Badge::new("Failed", Tone::Danger)),
                    )
                    .child(Progress::new("copy", "Copying", 0.62)),
            )
    }

    fn lists(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search.read(cx).value().to_lowercase();
        let rows: Vec<_> = FILES
            .iter()
            .enumerate()
            .filter(|(_, f)| f.0.to_lowercase().contains(&query))
            .map(|(i, &(name, about, icon))| {
                ListRow::new(("file", i), name).subtitle(about).icon(icon).selected(self.chosen == i).on_click(cx.listener(move |this, _, _, cx| {
                    this.chosen = i;
                    cx.notify();
                }))
            })
            .collect();
        let none = rows.is_empty();
        v_flex()
            .h_full()
            .gap(space::MD)
            .child(search_field(&self.search, "Clear filter", cx))
            .child(v_flex().gap(space::XXS).children(rows))
            .when(none, |d| {
                d.child(div().h(px(220.)).child(empty_state(IconName::SearchX, "No files match", "Try a shorter name.", cx)))
            })
    }

    fn forms(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity();
        let on = self.parts.iter().filter(|p| **p).count();
        let all = me.clone();
        let name = self.name.read(cx).value().to_string();
        let wrong = name.contains('/').then_some("Take out the slash.");
        v_flex()
            .gap(space::LG)
            .child(
                card(cx)
                    .child(Checkbox::new("all", "Copy everything", on == 3).mixed(on > 0 && on < 3).on_change(move |on, _, cx| {
                        all.update(cx, |this, cx| { this.parts = [on; 3]; cx.notify(); });
                    }))
                    .child(v_flex().pl(space::LG).children(["Names", "Dates", "Permissions"].into_iter().enumerate().map(|(i, label)| {
                        let me = me.clone();
                        Checkbox::new(("part", i), label, self.parts[i]).on_change(move |on, _, cx| {
                            me.update(cx, |this, cx| { this.parts[i] = on; cx.notify(); });
                        })
                    })))
                    .child(Chips::new("chips", "Kinds", ["Names", "Dates", "Permissions"].into_iter().zip(self.parts)).on_toggle({
                        let me = me.clone();
                        move |i, _, cx| me.update(cx, |this, cx| { this.parts[i] ^= true; cx.notify(); })
                    }))
                    .child(Checkbox::new("fixed", "Set by the system", true).disabled(true))
                    .child(divider(cx))
                    .child(RadioGroup::new("keep", "When a name is taken", Some(self.keep))
                        .option_with("Keep both", "The new one gets a number")
                        .option_with("Replace", "The old one goes to the Recycle Bin")
                        .option("Skip")
                        .on_select(adapt(cx.listener(|this, i: &usize, _, cx| { this.keep = *i; cx.notify(); })))),
            )
            .child(
                card(cx)
                    .child(Field::new("Folder name", text_input(&self.name, cx)).hint("Any name without a slash").error(wrong))
                    .child(Field::new("Save in", Select::new("place", "Save in", PLACES, self.place).placeholder("Choose a folder")
                        .on_select(adapt(cx.listener(|this, i: &usize, _, cx| { this.place = Some(*i); cx.notify(); }))))),
            )
            .child(
                card(cx)
                    .child(SettingRow::new("Text size", Stepper::new("count", "Text size", self.count, 8..=32).step(2).unit(" px")
                        .on_change(adapt(cx.listener(|this, v: &i64, _, cx| { this.count = *v; cx.notify(); })))).about("Applies to new windows"))
                    .child(divider(cx))
                    .child(
                        kit::PictureCards::new("places", "Place", Some(0))
                            .card("place-low", "At the bottom", "Along the lower edge", div().size_full().flex().items_end().child(div().w_full().h(px(12.)).bg(Palette::get(cx).selected)))
                            .card("place-side", "At the side", "Along the left edge", div().h_full().w(px(12.)).bg(Palette::get(cx).selected)),
                    )
                    .child(SettingRow::new("Accent", Swatches::new("accent", "Accent", style::ACCENTS.into_iter().take(4)
                        .zip(["First", "Second", "Third", "Fourth"]).map(|(c, n)| (Palette::new(false, Some(c)).accent, n)), Some(self.accent))
                        .on_select(adapt(cx.listener(|this, i: &usize, _, cx| { this.accent = *i; cx.notify(); })))).icon(IconName::Palette))
                    .child(divider(cx))
                    .child(SettingRow::new("Off", h_flex().gap(space::MD)
                        .child(Segmented::new("off-seg", ["One", "Two"], 0).disabled(true))
                        .child(Slider::new("off-slide", "Off", 0.4).disabled(true))))
                    .child(Switch::new("off-switch", "A setting that is off limits", true).disabled(true))
                    .child(Link::new("more", "Open the full settings").on_click(cx.listener(|this, _, _, cx| { this.page = 0; cx.notify(); }))),
            )
            .child(card(cx).child(typography::LABEL.apply(div()).child("Processor, over the last minute")).child(div().h(px(96.)).child(History::new("history", "Processor",
                (0..60).map(|i| 0.45 + 0.35 * (i as f32 / 6.).sin() * (i as f32 / 17.).cos()).collect::<Vec<_>>(), 60, |back, v| format!("{:.0}%, {back} s ago", v * 100.).into()))))
            .child(Pieces::split("pieces", "A file in four stretches", 0.5, [0.9, 0.6, 0.4, 0.1].map(|full| Piece { share: 1., full, live: true })))
            .child(Pieces::map("map", "Which parts are here", 0.6, (0..120).map(|i| ((i as f32 * 0.21).sin() + 0.4).clamp(0., 1.)).collect::<Vec<_>>()))
            .child(kit::Progress::busy("busy", "Looking"))
            .child(kit::Steps::new("steps", "Install", ["Apps", "Look", "Check", "Done"], 1))
            .child(Portions::new("portions", "A disk", [Portion::new(1., "Start", "100 MB"), Portion::new(600., "C:", "600 GB").full(0.4), Portion::new(300., "D:", "300 GB").full(0.8)]).selected(Some(1)))
            .child(div().h(px(64.)).child(Waveform::new("wave", "Place in the recording", (0..400).map(|i| (i as f32 * 0.05).sin().abs() * (i as f32 * 0.31).cos().abs()).collect::<Vec<_>>())
                .at(self.heard).part(0.1, 0.9).on_seek(cx.listener(|this, to: &f32, _, cx| { this.heard = *to; cx.notify(); }).adapt())))
            .child(div().relative().w(px(240.)).h(px(135.)).bg(Palette::get(cx).selected)
                .child(CropBox::new("crop", "Part to keep", self.crop, (240., 135.)).on_change(cx.listener(|this, to: &kit::CropPart, _, cx| { this.crop = *to; cx.notify(); }).adapt())))
            .child(setting_group("Pointer", [
                SettingRow::new("Main button", Segmented::new("group-seg", ["Left", "Right"], 0)).into_any_element(),
                SettingRow::new("Speed", Slider::new("group-slide", "Speed", 0.5)).into_any_element(),
            ], cx))
            .child(card(cx).child(Calendar::new("date", self.date, CalendarNames::english()).today(TODAY)
                .on_select(adapt(cx.listener(|this, d: &Date, _, cx| { this.date = *d; cx.notify(); })))))
            .child(card(cx)
                .child(figure("1.024"))
                .child(div().h(px(140.)).child(Keypad::new("pad")
                    .row(["7", "8", "9"].map(PadKey::new))
                    .row(["4", "5", "6"].map(PadKey::new))
                    .row([PadKey::new("C").kind(ButtonKind::Ghost).name("Clear"), PadKey::new("0"), PadKey::new("=").kind(ButtonKind::Primary).name("Equals")])
                    .on_press(adapt(cx.listener(|this, i: &usize, _, cx| { this.last = format!("Key {i}"); cx.notify(); }))))))
    }

    fn items(&self, cx: &mut Context<Self>) -> Vec<MenuItem> {
        let me = cx.entity();
        let item = |label: &'static str| {
            let me = me.clone();
            MenuItem::new(label).on_click(move |_, _, cx| me.update(cx, |this, cx| {
                this.last = format!("Chose {label}");
                cx.notify();
            }))
        };
        vec![
            item("Open").icon(IconName::FolderOpen).keys("Enter"),
            item("Rename").icon(IconName::Pencil).keys("F2"),
            item("Paste").icon(IconName::ClipboardPaste).disabled(true),
            MenuItem::separator(),
            item("Show hidden").checked(true),
            MenuItem::separator(),
            item("Delete").icon(IconName::Trash).danger(),
        ]
    }

    fn menus(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let ask = |which: u8| cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            this.asking = Some(which);
            cx.notify();
        });
        let (rename, delete, by_hand) = (ask(0), ask(1), ask(2));
        v_flex()
            .gap(space::LG)
            .child(typography::BODY.apply(div()).id("last").role(gpui::Role::Status).aria_label(self.last.clone()).text_color(p.text_muted).child(self.last.clone()))
            .child(card(cx).child(h_flex().gap(space::SM)
                .child(MenuButton::new("menu", "Actions", self.items(cx)))
                .child(MenuButton::new("small", "Compact", self.items(cx)).compact())
                .child(MenuButton::new("dots", "More actions", self.items(cx)).icon_only(IconName::Settings2))
                .child(Popover::new("pop", "Volume", |_, _| {
                    v_flex().gap(space::SM).child("Anything fits in here").child(Button::new("inside", "A button"))
                }).icon(IconName::Volume2))))
            .child(ContextMenu::new("target", "File", card(cx).child(
                ListRow::new("file", "proposal.pdf").subtitle("Right click, or Shift+F10").icon(IconName::FileText).on_click(|_, _, _| {}),
            ), self.items(cx)))
            .child(card(cx).child(h_flex().gap(space::SM)
                .child(Button::new("ask", "Rename...").on_click(rename))
                .child(Button::new("ask-delete", "Delete forever...").kind(ButtonKind::Danger).on_click(delete))
                .child(Button::new("ask-by-hand", "Asked by a program...").on_click(by_hand))))
    }

    /// 0 for a form, 1 for what cannot be undone, 2 for what a program asked.
    fn dialog(&self, which: u8, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity();
        let done = move |answer, _: &mut Window, cx: &mut gpui::App| me.update(cx, |this, cx| {
            this.asking = None;
            this.last = format!("Answered {answer:?}");
            cx.notify();
        });
        if which == 2 {
            Dialog::new("agent-dialog", "An agent asked for this. Allow it?", "Allow").text("The file will be opened.").content(div().child("C:\\notes.txt"))
                .cancel("Don't allow").always("Allow until the app closes").by_hand().on_answer(done)
        } else if which == 1 {
            Dialog::new("delete-dialog", "Delete 3 files forever?", "Delete").text("They do not go to the Recycle Bin.").cancel("Cancel").danger().on_answer(done)
        } else {
            let empty = self.name.read(cx).value().trim().is_empty();
            Dialog::new("rename-dialog", "Rename folder", "Rename").content(Field::new("New name", text_input(&self.name, cx)))
                .cancel("Cancel").confirm_disabled(empty).on_answer(done)
        }
    }

    fn layout(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity();
        let mut rows: Vec<(usize, u64)> = (0..500).map(|i| (i, (i as u64 * 7919) % 4096)).collect();
        let (column, down) = self.order;
        rows.sort_by_key(|r| if column == 0 { r.0 as u64 } else { r.1 });
        if down {
            rows.reverse();
        }
        let table = Table::new("processes", "Processes", vec![Column::new("Name"), Column::new("Memory").width(px(110.)).end()], rows.len(), move |row, column, _, _| {
            let (id, size) = rows[row];
            if column == 0 { format!("process-{id}.exe") } else { format!("{size} MB") }
        })
            .sorted(column, down)
            .selected(self.process)
            .on_sort(adapt(cx.listener(|this, c: &usize, _, cx| {
                this.order = (*c, this.order.0 == *c && !this.order.1);
                cx.notify();
            })))
            .on_select(adapt(cx.listener(|this, r: &usize, _, cx| { this.process = Some(*r); cx.notify(); })));
        let mut hidden = usize::MAX;
        let tree = TREE.iter().enumerate().filter_map(|(i, &(name, depth, branch))| {
            if depth > hidden {
                return None;
            }
            hidden = if branch && self.closed[i.min(1)] { depth } else { usize::MAX };
            let me = me.clone();
            Some(ListRow::new(("tree", i), name).icon(IconName::Folder).branch(depth, branch.then(|| !self.closed[i.min(1)])).on_toggle(move |open, _, cx| {
                me.update(cx, |this, cx| { this.closed[i.min(1)] = !open; cx.notify(); });
            }))
        }).collect::<Vec<_>>();
        let mut tabs = Tabs::new("tabs", self.tab);
        for n in &self.tabs {
            tabs = tabs.tab_with(IconName::FileText, format!("Document {n}"));
        }
        let tabs = tabs
            .on_select(adapt(cx.listener(|this, i: &usize, _, cx| { this.tab = *i; cx.notify(); })))
            .on_close("Close tab", adapt(cx.listener(|this, i: &usize, _, cx| {
                this.tabs.remove(*i);
                this.tab = this.tab.min(this.tabs.len().saturating_sub(1));
                cx.notify();
            })));
        let side = v_flex().p(space::XS).children(tree).child(
            Disclosure::new("details", "Details", self.more).content(typography::CAPTION.apply(div()).child("Drag the edge to resize."))
                .on_toggle(adapt(cx.listener(|this, on: &bool, _, cx| { this.more = *on; cx.notify(); }))),
        );
        v_flex().size_full()
            .child(toolbar().child(tabs))
            .child(divider(cx))
            .child(div().flex_1().min_h_0().child(Split::new("split", "Side pane width", self.side, side, div().size_full().pl(space::XS).child(table))
                .on_resize(adapt(cx.listener(|this, w: &gpui::Pixels, _, cx| { this.side = *w; cx.notify(); })))))
            .child(status_bar(cx).child("500 processes"))
    }

    fn feedback(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let toast = |tone: Tone, undo: bool| cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            let me = cx.entity();
            this.toasts.update(cx, |t, cx| if undo {
                t.show_with("3 files moved to the Recycle Bin", tone, "Undo", move |_, cx| me.update(cx, |this, cx| {
                    this.clicks += 1;
                    cx.notify();
                }), cx)
            } else {
                t.show("The drive is almost full", tone, cx)
            });
        });
        let (undo, warn) = (toast(Tone::Success, true), toast(Tone::Warning, false));
        v_flex().gap(space::LG)
            .when(self.offline, |d| d.child(Banner::new("offline", "No connection. Changes stay on this PC.", Tone::Warning)
                .action(Button::new("retry", "Try again"))
                .on_close("Dismiss", { let me = cx.entity(); move |_, cx| me.update(cx, |this, cx| { this.offline = false; cx.notify(); }) })))
            .child(Banner::new("failed", "The file could not be saved: the disk is full.", Tone::Danger))
            .child(card(cx).child(h_flex().gap(space::SM)
                .child(Button::new("undo", "Notice with undo").on_click(undo))
                .child(Button::new("warn", "Warning notice").on_click(warn))
                .child(typography::CAPTION.apply(div()).child(format!("Undone {} times", self.clicks)))))
            .child(card(cx).child(h_flex().gap(space::SM).child(Spinner::new("Loading")).child("Loading"))
                .child(skeleton(cx).w(px(320.))).child(skeleton(cx).w(px(240.))).child(skeleton(cx).w(px(280.))))
    }

    fn icons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        v_flex().gap(space::LG).children([icon::MD, icon::XL, px(28.)].map(|side| {
            card(cx).child(
                h_flex().flex_wrap().gap(space::LG).children(ICONS.map(|name| Icon::new(name).size(side).text_color(p.text))),
            )
        }))
    }
}

/// `cx.listener` hands events by reference. The kit's value callbacks pass plain values.
trait Adapt<T: 'static>: Fn(&T, &mut Window, &mut gpui::App) + Sized + 'static {
    fn adapt(self) -> impl Fn(T, &mut Window, &mut gpui::App) + 'static {
        move |value, window, cx| self(&value, window, cx)
    }
}
impl<T: 'static, F: Fn(&T, &mut Window, &mut gpui::App) + 'static> Adapt<T> for F {}

impl Render for Gallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let content = match self.page {
            0 => self.controls(cx).into_any_element(),
            1 => self.lists(cx).into_any_element(),
            2 => self.icons(cx).into_any_element(),
            3 => self.forms(cx).into_any_element(),
            4 => self.menus(cx).into_any_element(),
            5 => self.layout(cx).into_any_element(),
            6 => self.feedback(cx).into_any_element(),
            _ => self.look.clone().into_any_element(),
        };
        let sidebar = v_flex()
            .w(px(208.))
            .flex_shrink_0()
            .p(space::SM)
            .gap(space::XXS)
            .child(section_label("Kit", cx))
            .children(PAGES.iter().enumerate().map(|(i, &(name, icon))| {
                ListRow::new(("page", i), name).icon(icon).selected(self.page == i).on_click(cx.listener(move |this, _, _, cx| {
                    this.page = i;
                    cx.notify();
                }))
            }));
        let body = h_flex()
            .flex_1()
            .min_h_0()
            .items_start()
            .child(sidebar)
            .child(div().id("page").flex_1().h_full().min_w_0().overflow_y_scroll().p(space::LG).child(content));
        let footer = h_flex()
            .h(px(36.))
            .flex_shrink_0()
            .justify_end()
            .gap(space::LG)
            .px(space::LG)
            .child(key_hint("Next control", "Tab", cx))
            .child(key_hint("Press", "Enter", cx));
        let bar = typography::BODY.apply(div()).text_color(p.text_muted).child("Kit gallery");
        frame(labels::EN, bar, v_flex().flex_1().min_h_0().child(body).child(divider(cx)).child(footer)
            .children(self.asking.map(|which| self.dialog(which, cx))).child(self.toasts.clone()), cx)
    }
}

fn main() {
    kit::run(|cx| {
        kit::open("Kit gallery", size(px(900.), px(660.)), cx, |window, cx| cx.new(|cx| Gallery::new(window, cx)))
            .expect("the gallery window opens");
    });
}

fn window_card(id: &'static str, title: &'static str, icon: IconName) -> WindowCard {
    WindowCard::new(id, title, move |side| kit::Icon::new(icon).size(px(side)).into_any_element()).on_close("Close", |_, _| {})
}
