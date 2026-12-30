//! The fonts of the PC: seeing, installing and removing them.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

use std::{ffi::OsString, path::{Path, PathBuf}};

use gpui::{ClipboardItem, ExternalPaths, FontWeight, InteractiveElement, KeyDownEvent, PathPromptOptions};
use kit::{Palette, ScrollArea, Select, Split, tokens::{radius, typography}};
use system::{fileactions::install_font_for_user, fonts::{self, Family}};
use suite::prelude::*;

acts! {
    Select(usize),
    Show(usize),
    View(usize),
    Block(usize),
    PickChar(u32),
    CopyChar(u32),
    CopyCode(u32),
    Side(f32),
    List,
    Choose,
    Open { path: String },
    Back,
    Install { path: String },
    Remove { name: String },
}

const KINDS: [&str; 4] = ["ttf", "otf", "ttc", "otc"];
/// It has every accent of Portuguese.
const SAMPLE: &str = m!("À noite, vovô Kowalsky vê o ímã cair no pé do pinguim");
const SIZES: [f32; 5] = [14., 18., 24., 36., 56.];
const MAX_SEARCH_CHARS: usize = 256;

struct UnicodeBlock {
    name: &'static str,
    ranges: &'static [(u32, u32)],
}

const BLOCKS: &[UnicodeBlock] = &[
    UnicodeBlock { name: m!("Latino básico"), ranges: &[(0x0021, 0x007E)] },
    UnicodeBlock { name: m!("Latino estendido"), ranges: &[(0x00A0, 0x00FF), (0x0100, 0x017F)] },
    UnicodeBlock { name: m!("Pontuação"), ranges: &[(0x2010, 0x205E)] },
    UnicodeBlock { name: m!("Moedas"), ranges: &[(0x0024, 0x0024), (0x00A2, 0x00A5), (0x20A0, 0x20CF)] },
    UnicodeBlock { name: m!("Setas"), ranges: &[(0x2190, 0x21FF)] },
    UnicodeBlock { name: m!("Matemática"), ranges: &[(0x2200, 0x22FF)] },
    UnicodeBlock { name: m!("Desenho de caixas"), ranges: &[(0x2500, 0x257F)] },
    UnicodeBlock { name: m!("Formas geométricas"), ranges: &[(0x25A0, 0x25FF)] },
    UnicodeBlock { name: m!("Símbolos diversos"), ranges: &[(0x2600, 0x26FF), (0x2700, 0x27BF)] },
    UnicodeBlock { name: m!("Grego"), ranges: &[(0x0370, 0x03FF)] },
    UnicodeBlock { name: m!("Cirílico"), ranges: &[(0x0400, 0x04FF)] },
];

fn block_of(ch: char) -> Option<&'static UnicodeBlock> {
    let cp = ch as u32;
    BLOCKS.iter().find(|b| b.ranges.iter().any(|&(a, z)| (a..=z).contains(&cp)))
}

fn parse_codepoint(query: &str) -> Option<u32> {
    let q = query.trim();
    let hex = if let Some(rest) = q.strip_prefix("U+").or_else(|| q.strip_prefix("u+")) {
        rest
    } else if let Some(rest) = q.strip_prefix("0x").or_else(|| q.strip_prefix("0X")) {
        rest
    } else if (4..=6).contains(&q.len()) && q.bytes().all(|b| b.is_ascii_hexdigit()) {
        q
    } else {
        return None;
    };
    if hex.is_empty() || hex.len() > 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let cp = u32::from_str_radix(hex, 16).ok()?;
    char::from_u32(cp).filter(|c| !c.is_control()).map(|_| cp)
}

fn char_label(ch: char) -> String {
    let named = match ch {
        '!' => Some("Exclamação"),
        '"' => Some("Aspas"),
        '#' => Some("Cerquilha"),
        '$' => Some("Cifrão"),
        '%' => Some("Porcento"),
        '&' => Some("E comercial"),
        '\'' => Some("Apóstrofo"),
        '(' => Some("Abre parênteses"),
        ')' => Some("Fecha parênteses"),
        '*' => Some("Asterisco"),
        '+' => Some("Mais"),
        ',' => Some("Vírgula"),
        '-' => Some("Hífen"),
        '.' => Some("Ponto"),
        '/' => Some("Barra"),
        ':' => Some("Dois pontos"),
        ';' => Some("Ponto e vírgula"),
        '<' => Some("Menor que"),
        '=' => Some("Igual"),
        '>' => Some("Maior que"),
        '?' => Some("Interrogação"),
        '@' => Some("Arroba"),
        '[' => Some("Abre colchetes"),
        '\\' => Some("Barra invertida"),
        ']' => Some("Fecha colchetes"),
        '^' => Some("Acento circunflexo"),
        '_' => Some("Sublinhado"),
        '`' => Some("Crase"),
        '{' => Some("Abre chaves"),
        '|' => Some("Barra vertical"),
        '}' => Some("Fecha chaves"),
        '~' => Some("Til"),
        '¢' => Some("Centavo"),
        '£' => Some("Libra esterlina"),
        '¥' => Some("Iene"),
        '§' => Some("Seção"),
        '©' => Some("Copyright"),
        '®' => Some("Marca registrada"),
        '°' => Some("Grau"),
        '±' => Some("Mais ou menos"),
        '×' => Some("Multiplicação"),
        '÷' => Some("Divisão"),
        '–' => Some("Meia-risca"),
        '—' => Some("Travessão"),
        '‘' => Some("Aspas simples esquerda"),
        '’' => Some("Aspas simples direita"),
        '“' => Some("Aspas duplas esquerda"),
        '”' => Some("Aspas duplas direita"),
        '•' => Some("Marcador"),
        '…' => Some("Reticências"),
        '‰' => Some("Por mil"),
        '€' => Some("Euro"),
        '₿' => Some("Bitcoin"),
        '₹' => Some("Rúpia"),
        '₽' => Some("Rublo"),
        '₩' => Some("Won"),
        '₺' => Some("Lira turca"),
        '←' => Some("Seta esquerda"),
        '↑' => Some("Seta cima"),
        '→' => Some("Seta direita"),
        '↓' => Some("Seta baixo"),
        '↔' => Some("Seta horizontal"),
        '↕' => Some("Seta vertical"),
        '↖' => Some("Seta cima esquerda"),
        '↗' => Some("Seta cima direita"),
        '↘' => Some("Seta baixo direita"),
        '↙' => Some("Seta baixo esquerda"),
        '⇐' => Some("Seta dupla esquerda"),
        '⇒' => Some("Seta dupla direita"),
        '⇔' => Some("Seta dupla horizontal"),
        '∀' => Some("Para todo"),
        '∂' => Some("Derivada parcial"),
        '∃' => Some("Existe"),
        '∅' => Some("Conjunto vazio"),
        '∆' => Some("Delta"),
        '∈' => Some("Pertence"),
        '∉' => Some("Não pertence"),
        '∑' => Some("Somatório"),
        '∏' => Some("Produtório"),
        '√' => Some("Raiz quadrada"),
        '∞' => Some("Infinito"),
        '∫' => Some("Integral"),
        '≈' => Some("Aproximadamente igual"),
        '≠' => Some("Diferente"),
        '≤' => Some("Menor ou igual"),
        '≥' => Some("Maior ou igual"),
        '⊂' => Some("Subconjunto"),
        '∪' => Some("União"),
        '∩' => Some("Interseção"),
        'α' | 'Α' => Some("Alfa"),
        'β' | 'Β' => Some("Beta"),
        'γ' | 'Γ' => Some("Gama"),
        'δ' | 'Δ' => Some("Delta"),
        'ε' | 'Ε' => Some("Épsilon"),
        'θ' | 'Θ' => Some("Teta"),
        'λ' | 'Λ' => Some("Lambda"),
        'μ' | 'Μ' => Some("Mi"),
        'π' | 'Π' => Some("Pi"),
        'σ' | 'Σ' => Some("Sigma"),
        'φ' | 'Φ' => Some("Fi"),
        'ω' | 'Ω' => Some("Ômega"),
        '★' => Some("Estrela cheia"),
        '☆' => Some("Estrela vazia"),
        '♠' => Some("Espadas"),
        '♣' => Some("Paus"),
        '♥' => Some("Copas"),
        '♦' => Some("Ouros"),
        '♪' => Some("Colcheia"),
        '♫' => Some("Duas colcheias"),
        '✓' => Some("Marca de verificação"),
        '✔' => Some("Marca de verificação forte"),
        '✕' | '✖' => Some("Xis"),
        '☀' => Some("Sol"),
        '☁' => Some("Nuvem"),
        '☂' => Some("Guarda-chuva"),
        '☃' => Some("Boneco de neve"),
        '⚡' => Some("Raio"),
        '⚠' => Some("Aviso"),
        '❤' => Some("Coração"),
        '™' => Some("Marca comercial"),
        '■' => Some("Quadrado cheio"),
        '□' => Some("Quadrado vazio"),
        '●' => Some("Círculo cheio"),
        '○' => Some("Círculo vazio"),
        '▲' => Some("Triângulo cima"),
        '▼' => Some("Triângulo baixo"),
        '◄' | '◀' => Some("Triângulo esquerda"),
        '►' | '▶' => Some("Triângulo direita"),
        '◆' => Some("Losango cheio"),
        '◇' => Some("Losango vazio"),
        _ => None,
    };
    if let Some(name) = named {
        return name.to_owned();
    }
    if ch.is_ascii_uppercase() {
        return format!("Letra maiúscula {ch}");
    }
    if ch.is_ascii_lowercase() {
        return format!("Letra minúscula {ch}");
    }
    if ch.is_ascii_digit() {
        return format!("Dígito {ch}");
    }
    if let Some(block) = block_of(ch) {
        return format!("{} · U+{:04X}", lang::say(block.name), ch as u32);
    }
    format!("U+{:04X}", ch as u32)
}

fn chars_in_block(block_idx: usize) -> Vec<char> {
    let Some(block) = BLOCKS.get(block_idx) else { return Vec::new() };
    let mut out = Vec::new();
    for &(start, end) in block.ranges {
        for cp in start..=end {
            if let Some(c) = char::from_u32(cp) && !c.is_control() {
                out.push(c);
            }
        }
    }
    out
}

fn search_chars(block_idx: usize, query: &str) -> Vec<char> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return chars_in_block(block_idx);
    }
    let mut out = Vec::new();
    let push = |out: &mut Vec<char>, c: char| {
        if !c.is_control() && !out.contains(&c) && out.len() < MAX_SEARCH_CHARS {
            out.push(c);
        }
    };
    if let Some(cp) = parse_codepoint(trimmed) && let Some(c) = char::from_u32(cp) {
        push(&mut out, c);
    }
    let mut chars = trimmed.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) && !c.is_whitespace() {
        push(&mut out, c);
    }
    let needle = apps::fold(trimmed);
    let hex_needle = trimmed.trim_start_matches("U+").trim_start_matches("u+").trim_start_matches("0x").trim_start_matches("0X").to_ascii_uppercase();
    for block in BLOCKS {
        let block_match = apps::fold(lang::say(block.name)).contains(&needle);
        for &(start, end) in block.ranges {
            for cp in start..=end {
                if out.len() >= MAX_SEARCH_CHARS {
                    return out;
                }
                let Some(c) = char::from_u32(cp).filter(|c| !c.is_control()) else { continue };
                let code = format!("{cp:04X}");
                let hit = (!hex_needle.is_empty() && hex_needle.len() >= 2 && hex_needle.bytes().all(|b| b.is_ascii_hexdigit()) && code.contains(&hex_needle))
                    || apps::fold(&char_label(c)).contains(&needle)
                    || block_match;
                if hit {
                    push(&mut out, c);
                }
            }
        }
    }
    out
}

fn is_font(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| KINDS.contains(&e.to_ascii_lowercase().as_str()))
}

/// The fonts of the PC, and which of them this user installed.
struct Here {
    all: Vec<Family>,
    mine: Vec<PathBuf>,
}

impl Here {
    fn read() -> anyhow::Result<Self> {
        let mut all = fonts::installed()?;
        // A name with a dot is for the system only.
        all.retain(|f| !f.name.starts_with(['.', '@']));
        Ok(Self { all, mine: fonts::mine().into_iter().map(|m| m.1).collect() })
    }

    fn is_mine(&self, family: &Family) -> bool {
        family.files.iter().any(|f| self.mine.iter().any(|m| m.as_os_str().eq_ignore_ascii_case(f.as_os_str())))
    }
}

pub struct Fonts {
    search: Entity<InputState>,
    sample: Entity<InputState>,
    char_search: Entity<InputState>,
    here: Feed<Here>,
    selected: Option<String>,
    only_mine: bool,
    view: usize,
    block: usize,
    picked: char,
    side: f32,
    /// A file that is looked at before it is installed.
    file: Option<(PathBuf, Vec<Family>)>,
    busy: bool,
    focus: gpui::FocusHandle,
    _typing: [gpui::Subscription; 3],
}

impl EventEmitter<Note> for Fonts {}

impl Fonts {
    fn shown(&self, cx: &gpui::App) -> Vec<&Family> {
        let wanted = self.search.read(cx).value().to_lowercase();
        let Some(here) = self.here.get() else { return Vec::new() };
        here.all.iter().filter(|f| f.name.to_lowercase().contains(&wanted) && (!self.only_mine || here.is_mine(f))).collect()
    }

    /// Reads the list again, and goes to `name` when it is given.
    fn load(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        job(cx, Here::read, move |this, read, cx| {
            this.here = Feed::from(read);
            this.busy = false;
            let known = |n: &String| this.here.get().is_some_and(|h| h.all.iter().any(|f| f.name == *n));
            this.selected = name.or(this.selected.take()).filter(known).or_else(|| this.shown(cx).first().map(|f| f.name.clone()));
        });
    }

    fn look(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let from = path.clone();
        let read = move || -> anyhow::Result<_> {
            let inside = fonts::in_file(&from)?;
            anyhow::ensure!(!inside.is_empty(), t!("não há fonte nele"));
            Ok((inside, std::fs::read(&from)?))
        };
        job(cx, read, move |this, read, cx| match read.and_then(|(inside, bytes)| {
            // Known to this window only.
            cx.text_system().add_fonts(vec![bytes.into()])?;
            Ok(inside)
        }) {
            Ok(inside) => this.file = Some((path, inside)),
            Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("O arquivo não abriu: {e:#}").into()))),
        });
    }

    fn install(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.busy = true;
        let work = move || -> anyhow::Result<Vec<Family>> {
            let mut names = Vec::new();
            for path in &paths {
                anyhow::ensure!(is_font(path), tf!("{} não é uma fonte", path.display()));
                names.extend(fonts::in_file(path)?);
                install_font_for_user(path)?;
            }
            Ok(names)
        };
        job(cx, work, |this, done, cx| match done {
            Ok(families) => {
                let name = families.first().map(|f| f.name.clone());
                let said = match (&name, families.len()) {
                    (Some(name), 1) => tf!("{name} instalada"),
                    (_, n) => tn!(n, "1 fonte instalada", "{n} fontes instaladas"),
                };
                cx.emit(Note::Done(said.into()));
                this.file = None;
                this.load(name, cx);
            }
            Err(e) => {
                cx.emit(Note::Refused(Refusal::Failed(tf!("A fonte não foi instalada: {e:#}").into())));
                // Some may have been, before the one that failed.
                this.load(None, cx);
            }
        });
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key == "o" && e.keystroke.modifiers.control {
            cx.stop_propagation();
            self.send(Act::Choose, window, cx);
        }
    }

    fn take(&mut self, mut paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        match paths.len() {
            0 => {}
            1 => self.look(paths.remove(0), cx),
            _ => self.install(paths, cx),
        }
    }
}

impl Part for Fonts {
    type Act = Act;
    const INFO: Info = Info::app("fonts", m!("Fontes"), IconName::Type, Group::Apps, 960., 660.)
        .step("4.18", "rf-win: fonts")
        .moves(&["select", "show", "side", "choose", "back"])
        .own(&["view", "block", "pick-char", "copy-char", "copy-code"])
        .commands(&[
            Command::read("list", "Lists the installed fonts"),
            Command::reaches("open", "Shows a font file without installing it", m!("O arquivo de fonte será aberto.")).with(r#"{"path":"C:\\Fontes\\Inter.ttf"}"#),
            Command::reaches("install", "Installs a font for this user", m!("A fonte será instalada e aparecerá em todos os programas.")).with(r#"{"path":"C:\\Fontes\\Inter.ttf"}"#),
            Command::destructive("remove", "Removes a font of this user", m!("A fonte deixa de aparecer em todos os programas.")).with(r#"{"name":"Inter"}"#),
        ])
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let search = text_field(t!("Buscar fonte"), window, cx);
        let sample = text_field(t!("Texto de amostra"), window, cx);
        let char_search = text_field(t!("Buscar caractere ou U+XXXX"), window, cx);
        let _typing = [
            cx.observe(&search, |_, _, cx| cx.notify()),
            cx.observe(&sample, |_, _, cx| cx.notify()),
            cx.observe(&char_search, |_, _, cx| cx.notify()),
        ];
        let mut this = Self {
            search,
            sample,
            char_search,
            here: Feed::Loading,
            selected: None,
            only_mine: false,
            view: 0,
            block: 0,
            picked: 'A',
            side: 300.,
            file: None,
            busy: false,
            focus,
            _typing,
        };
        this.load(None, cx);
        this
    }

    fn begin(&mut self, args: Vec<OsString>, _: &mut Window, cx: &mut Context<Self>) {
        self.take(args.into_iter().map(PathBuf::from).collect(), cx);
    }

    fn search(&self, _: &gpui::App) -> Option<Entity<InputState>> {
        Some(self.search.clone())
    }

    fn reload(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.load(None, cx);
    }

    fn act(&mut self, act: Act, _: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::Select(row) => self.selected = self.shown(cx).get(row).map(|f| f.name.clone()),
            Act::Show(which) => {
                self.only_mine = which == 1;
                self.selected = self.shown(cx).first().map(|f| f.name.clone());
            }
            Act::View(which) => self.view = which.min(1),
            Act::Block(which) => {
                self.block = which.min(BLOCKS.len() - 1);
                if self.char_search.read(cx).value().trim().is_empty() && let Some(first) = chars_in_block(self.block).into_iter().next() {
                    self.picked = first;
                }
            }
            Act::PickChar(cp) => {
                if let Some(c) = char::from_u32(cp) {
                    self.picked = c;
                }
            }
            Act::CopyChar(cp) => {
                if let Some(c) = char::from_u32(cp) {
                    cx.write_to_clipboard(ClipboardItem::new_string(c.to_string()));
                    cx.emit(Note::Done(tf!("Caractere {} copiado", c).into()));
                }
            }
            Act::CopyCode(cp) => {
                let code = format!("U+{cp:04X}");
                cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
                cx.emit(Note::Done(tf!("Código {code} copiado").into()));
            }
            Act::Side(width) => self.side = width,
            Act::List => return Ok(self.here.get().into_iter().flat_map(|h| &h.all).map(|f| f.name.clone()).collect()),
            Act::Choose => {
                let asked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some(t!("Abrir").into()) });
                cx.spawn(async move |this, cx| {
                    if let Some(paths) = chosen(&this, asked, cx).await {
                        let _ = this.update(cx, |this, cx| this.take(paths, cx));
                    }
                }).detach();
            }
            Act::Open { path } => self.look(path.into(), cx),
            Act::Back => self.file = None,
            Act::Install { path } => self.install(vec![path.into()], cx),
            Act::Remove { name } => {
                let Some(files) = self.here.get().and_then(|h| h.all.iter().find(|f| f.name == name).filter(|f| h.is_mine(f))).map(|f| f.files.clone()) else {
                    return Err(Refusal::Failed(t!("Só dá para remover uma fonte que você instalou.").into()));
                };
                self.busy = true;
                job(cx, move || fonts::remove(&files), move |this, done, cx| {
                    match done {
                        Ok(_) => cx.emit(Note::Done(tf!("{name} removida").into())),
                        Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("A fonte não foi removida: {e:#}").into()))),
                    }
                    this.load(None, cx);
                });
            }
        }
        done()
    }
}

impl Fonts {
    /// How a family looks: every size, then every style.
    fn specimen(&self, family: &Family, cx: &gpui::App) -> impl IntoElement + use<> {
        let typed = self.sample.read(cx).value();
        let sample: SharedString = if typed.trim().is_empty() { lang::say(SAMPLE).into() } else { typed };
        let name = SharedString::from(family.name.clone());
        let line = {
            let (name, sample) = (name.clone(), sample.clone());
            move |size: f32, weight: u32, italic: bool| {
                div().font_family(name.clone()).font_weight(FontWeight(weight as f32)).when(italic, |d| d.italic())
                    .text_size(px(size)).line_height(px(size * 1.4)).child(sample.clone())
            }
        };
        let regular = family.styles.iter().min_by_key(|s| (s.italic, s.weight.abs_diff(400))).map_or((400, false), |s| (s.weight, s.italic));
        v_flex().gap(space::LG)
            .children(SIZES.map(|size| v_flex().child(muted(format!("{size}"), cx)).child(line(size, regular.0, regular.1))))
            .child(v_flex().child(muted(t!("Letras e números"), cx)).child(
                div().font_family(name).font_weight(FontWeight(regular.0 as f32)).text_size(px(24.)).line_height(px(34.))
                    .child(t!("ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz ÁÂÃÀÇÉÊÍÓÔÕÚ áâãàçéêíóôõú 0123456789 R$ € % & @ ? ! ( ) [ ] { } # * + ="))))
            .when(family.styles.len() > 1, |d| d.child(section_label(t!("Estilos"), cx))
                .children(family.styles.iter().map(|s| v_flex().child(muted(s.name.clone(), cx)).child(line(24., s.weight, s.italic)))))
    }

    /// Interactive Unicode character map (`charmap.exe` parity) for the selected font family.
    fn charmap(&self, family: &Family, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = Palette::get(cx);
        let query = self.char_search.read(cx).value().to_string();
        let chars = search_chars(self.block, &query);
        let picked = if chars.contains(&self.picked) {
            self.picked
        } else {
            chars.first().copied().unwrap_or(self.picked)
        };
        let cp = picked as u32;
        let name = SharedString::from(family.name.clone());
        let regular = family.styles.iter().min_by_key(|s| (s.italic, s.weight.abs_diff(400))).map_or(400, |s| s.weight);

        let controls = h_flex().gap(space::SM).items_center().flex_shrink_0()
            .child(div().w(px(210.)).flex_shrink_0().child(
                Select::new("char-block", t!("Bloco Unicode"), BLOCKS.iter().map(|b| lang::say(b.name)), Some(self.block))
                    .on_select(pick(cx, Act::Block)),
            ))
            .child(div().flex_1().min_w_0().child(search_field(&self.char_search, t!("Limpar"), cx)));

        let preview = kit::card(cx).p(space::MD).flex().flex_row().items_center().gap(space::MD).flex_shrink_0()
            .child(
                div().size(px(80.)).flex_shrink_0().rounded(radius::MEDIUM).bg(p.pane).border_1().border_color(p.border)
                    .flex().items_center().justify_center()
                    .font_family(name.clone()).font_weight(FontWeight(regular as f32)).text_size(px(48.)).text_color(p.text)
                    .child(picked.to_string()),
            )
            .child(
                v_flex().flex_1().min_w_0().gap(space::XS)
                    .child(typography::TITLE.apply(div()).truncate().child(char_label(picked)))
                    .child(muted(format!("U+{cp:04X} · &#{cp};"), cx)),
            )
            .child(
                h_flex().gap(space::SM).flex_shrink_0()
                    .child(Button::new("copy-char", t!("Copiar")).kind(ButtonKind::Primary).icon(IconName::Copy).on_click(press(cx, Act::CopyChar(cp))))
                    .child(Button::new("copy-code", t!("Copiar código")).on_click(press(cx, Act::CopyCode(cp)))),
            );

        let grid: gpui::AnyElement = if chars.is_empty() {
            kit::empty_state(IconName::Search, t!("Nenhum caractere"), t!("Tente outro nome ou código U+XXXX."), cx).into_any_element()
        } else {
            let tiles = chars.into_iter().map(|ch| {
                let code = ch as u32;
                let selected = ch == picked;
                let label = format!("{} (U+{code:04X})", char_label(ch));
                kit::plate(("glyph", code as usize), label, cx, {
                    let this = cx.entity();
                    move |_, cx| {
                        this.update(cx, |this, cx| {
                            this.picked = ch;
                            cx.notify();
                        });
                    }
                })
                .size(px(44.))
                .rounded(radius::MEDIUM)
                .border_1()
                .border_color(if selected { p.accent } else { p.border })
                .bg(if selected { p.primary } else { p.pane })
                .font_family(name.clone())
                .font_weight(FontWeight(regular as f32))
                .text_size(px(20.))
                .text_color(p.text)
                .flex()
                .items_center()
                .justify_center()
                .child(ch.to_string())
            });
            ScrollArea::new("charmap-grid", h_flex().flex_wrap().gap(space::XS).pb(space::LG).children(tiles)).into_any_element()
        };

        v_flex().flex_1().min_h_0().gap(space::MD).child(controls).child(preview).child(div().flex_1().min_h_0().child(grid)).into_any_element()
    }
}

impl Render for Fonts {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.shown(cx);
        let at = self.selected.as_ref().and_then(|s| shown.iter().position(|f| f.name == *s))
            // The chosen one may not be among those found.
            .or((!shown.is_empty()).then_some(0));
        let rows: Vec<Vec<SharedString>> = shown.iter().map(|f| vec![f.name.clone().into(), f.styles.len().to_string().into()]).collect();
        let none = rows.is_empty();
        let list = self.here.show(IconName::Type, cx, |_| {
            if none {
                kit::empty_state(IconName::Type, t!("Nenhuma fonte"), if self.only_mine { t!("As que você instalar aparecem aqui.") } else { t!("Tente outro nome.") }, cx).into_any_element()
            } else {
                table("fonts", t!("Fontes"), &[(t!("Nome"), 0.), (t!("Estilos"), 72.)], rows, at, pick(cx, Act::Select)).into_any_element()
            }
        });
        let side = column()
            .child(search_field(&self.search, t!("Limpar"), cx))
            .child(Segmented::new("show", [t!("Todas"), t!("Instaladas por mim")], usize::from(self.only_mine)).on_select(pick(cx, Act::Show)))
            .child(v_flex().flex_1().min_h_0().child(list))
            .child(Button::new("choose", t!("Instalar fonte")).icon(IconName::Plus).disabled(self.busy).on_click(press(cx, Act::Choose)));
        let view_tabs = Segmented::new("fonts-view", [t!("Amostra"), t!("Mapa de caracteres")], self.view).on_select(pick(cx, Act::View));
        let sheet = |head: gpui::Div, families: Vec<&Family>, cx: &mut Context<Self>| {
            let body: gpui::AnyElement = if self.view == 1 && let Some(first) = families.first() {
                self.charmap(first, cx)
            } else {
                let many = families.len() > 1;
                v_flex().flex_1().min_h_0().gap(space::MD)
                    .child(kit::text_input(&self.sample, cx))
                    .child(ScrollArea::new("specimen", v_flex().gap(space::LG).pb(space::LG).children(families.into_iter().map(|f| {
                        v_flex().gap(space::LG).when(many, |d| d.child(section_label(f.name.clone(), cx))).child(self.specimen(f, cx))
                    }))))
                    .into_any_element()
            };
            column().child(head).child(body)
        };
        let title = |name: String| typography::TITLE.apply(div()).flex_1().min_w_0().truncate().child(name);
        let main = match (&self.file, at.map(|i| shown[i])) {
            (Some((path, inside)), _) => {
                let have = self.here.get().is_some_and(|h| inside.iter().all(|f| h.all.iter().any(|a| a.name == f.name && f.styles.iter().all(|s| a.styles.contains(s)))));
                sheet(row().child(IconButton::new("back", IconName::ChevronLeft, t!("Voltar às fontes")).on_click(press(cx, Act::Back)))
                    .child(title(inside[0].name.clone()))
                    .child(view_tabs)
                    .when(have, |d| d.child(Badge::new(t!("Já instalada"), Tone::Neutral)))
                    .child(Button::new("install", t!("Instalar")).kind(ButtonKind::Primary).icon(IconName::Plus).disabled(have || self.busy)
                        .on_click(press(cx, Act::Install { path: path.display().to_string() }))), inside.iter().collect(), cx)
            }
            (None, Some(family)) => {
                let mine = self.here.get().is_some_and(|h| h.is_mine(family));
                sheet(row().child(title(family.name.clone()))
                    .child(view_tabs)
                    .when(mine, |d| d.child(Button::new("remove", t!("Remover")).kind(ButtonKind::Danger).disabled(self.busy).on_click(press(cx, Act::Remove { name: family.name.clone() })))), vec![family], cx)
            }
            (None, None) => column(),
        };
        div().id("fonts-app").size_full().track_focus(&self.focus).on_key_down(cx.listener(Self::key))
            .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| this.take(files.paths().to_vec(), cx)))
            .child(Split::new("split", t!("Largura da lista"), px(self.side), side, main).on_resize(pick(cx, |w: gpui::Pixels| Act::Side(f32::from(w)))))
    }
}

fn main() {
    suite::run::<Fonts>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<Fonts>().check)().unwrap();
    }

    #[test]
    fn codepoints_parse_with_or_without_prefix() {
        assert_eq!(parse_codepoint("U+20AC"), Some(0x20AC));
        assert_eq!(parse_codepoint("u+00e9"), Some(0x00E9));
        assert_eq!(parse_codepoint("0x0041"), Some(0x0041));
        assert_eq!(parse_codepoint("2192"), Some(0x2192));
        assert_eq!(parse_codepoint("0x000A"), None);
        assert_eq!(parse_codepoint("xyz"), None);
        assert_eq!(parse_codepoint("U+"), None);
        assert_eq!(parse_codepoint(""), None);
    }

    #[test]
    fn blocks_are_non_empty_and_searchable() {
        for i in 0..BLOCKS.len() {
            assert!(!chars_in_block(i).is_empty(), "block {i} is empty");
        }
        assert_eq!(search_chars(0, "U+20AC").first().copied(), Some('€'));
        assert_eq!(search_chars(0, "→").first().copied(), Some('→'));
        assert!(search_chars(0, "seta").contains(&'→'));
        assert!(search_chars(0, "euro").contains(&'€'));
        assert_eq!(search_chars(0, ""), chars_in_block(0));
    }
}
