//! Emoji and symbols panel (`Win+.`): searchable catalog with recent picks in memory.

use crate::{Kind, clips, close_panel, close_when_left, toggle_panel, win};
use gpui::{
    App, AppContext, ClipboardItem, Context, Entity, FocusHandle, Focusable, Global, InteractiveElement, IntoElement,
    ParentElement, Render, Styled, Subscription, Window, div,
};
use kit::{
    Button, InputState, Palette, ScrollArea, Segmented, empty_state, h_flex, search_field, text_field,
    tokens::{space, typography},
    v_flex,
};
use rf_core::emoji::fold;
use rf_win::cliphist::paste;

pub const WIDTH: f32 = 420.;
pub const HEIGHT: f32 = 460.;
const MAX_RECENT: usize = 16;

struct Item {
    glyph: &'static str,
    keywords: &'static str,
    group: usize,
}

// 0: Expressões, 1: Gestos, 2: Símbolos, 3: Setas e Matemática, 4: Objetos
const ITEMS: &[Item] = &[
    // Expressões
    Item { glyph: "😀", keywords: "feliz sorriso happy smile grinning", group: 0 },
    Item { glyph: "😃", keywords: "alegre sorriso happy smile", group: 0 },
    Item { glyph: "😄", keywords: "sorriso olhos happy grin", group: 0 },
    Item { glyph: "😁", keywords: "sorriso grande beam", group: 0 },
    Item { glyph: "😂", keywords: "rindo lagrimas laugh joy lol", group: 0 },
    Item { glyph: "🤣", keywords: "rindo muito rofl laugh", group: 0 },
    Item { glyph: "😊", keywords: "timido sorriso blush smile", group: 0 },
    Item { glyph: "😇", keywords: "anjo inocente angel halo", group: 0 },
    Item { glyph: "🙂", keywords: "leve sorriso slight smile", group: 0 },
    Item { glyph: "😉", keywords: "piscadinha wink", group: 0 },
    Item { glyph: "😍", keywords: "apaixonado coracao love heart eyes", group: 0 },
    Item { glyph: "🥰", keywords: "carinho amor love hearts", group: 0 },
    Item { glyph: "😘", keywords: "beijo kiss love", group: 0 },
    Item { glyph: "😎", keywords: "oculos legal cool sunglasses", group: 0 },
    Item { glyph: "🤔", keywords: "pensando duvida think hmm", group: 0 },
    Item { glyph: "🤨", keywords: "sobrancelha desconfiado raised eyebrow", group: 0 },
    Item { glyph: "😐", keywords: "neutro serio neutral", group: 0 },
    Item { glyph: "🙄", keywords: "revirar olhos eye roll", group: 0 },
    Item { glyph: "😴", keywords: "sono dormindo sleep zzz", group: 0 },
    Item { glyph: "😮", keywords: "surpreso boca aberta surprised wow", group: 0 },
    Item { glyph: "😅", keywords: "suor nervoso aliviado sweat relief", group: 0 },
    Item { glyph: "😢", keywords: "triste choro sad cry tear", group: 0 },
    Item { glyph: "😭", keywords: "chorando muito crying loud", group: 0 },
    Item { glyph: "😤", keywords: "bravo frustrado triumph huff", group: 0 },
    Item { glyph: "😠", keywords: "raiva bravo angry mad", group: 0 },
    Item { glyph: "🤯", keywords: "mente explodindo mind blown", group: 0 },
    Item { glyph: "🥳", keywords: "festa comemoracao party celebrate", group: 0 },
    Item { glyph: "😬", keywords: "constrangido careta grimace", group: 0 },
    Item { glyph: "🤗", keywords: "abraco hug", group: 0 },
    Item { glyph: "🤫", keywords: "silencio segredo shush quiet", group: 0 },
    Item { glyph: "🤓", keywords: "nerd oculos geek", group: 0 },
    Item { glyph: "🙃", keywords: "invertido ironia upside down", group: 0 },
    // Gestos
    Item { glyph: "👍", keywords: "joinha ok positivo sim thumbs up yes", group: 1 },
    Item { glyph: "👎", keywords: "negativo nao thumbs down no", group: 1 },
    Item { glyph: "👏", keywords: "palmas parabens clap applause", group: 1 },
    Item { glyph: "🙌", keywords: "comemorar maos raised hands hooray", group: 1 },
    Item { glyph: "🙏", keywords: "obrigado por favor pray thanks please", group: 1 },
    Item { glyph: "🤝", keywords: "acordo aperto mao handshake deal", group: 1 },
    Item { glyph: "👋", keywords: "oi tchau aceno wave hello bye", group: 1 },
    Item { glyph: "👌", keywords: "perfeito ok", group: 1 },
    Item { glyph: "✌️", keywords: "paz vitoria peace victory", group: 1 },
    Item { glyph: "🤞", keywords: "dedos cruzados sorte crossed fingers luck", group: 1 },
    Item { glyph: "💪", keywords: "forca musculo strong muscle", group: 1 },
    Item { glyph: "👀", keywords: "olhos vendo eyes look", group: 1 },
    Item { glyph: "☝️", keywords: "atencao cima up point", group: 1 },
    Item { glyph: "👉", keywords: "direita apontar right point", group: 1 },
    Item { glyph: "👈", keywords: "esquerda apontar left point", group: 1 },
    Item { glyph: "👇", keywords: "baixo apontar down point", group: 1 },
    Item { glyph: "✍️", keywords: "escrevendo nota writing", group: 1 },
    Item { glyph: "🫶", keywords: "coracao maos heart hands", group: 1 },
    // Símbolos
    Item { glyph: "❤️", keywords: "coracao amor vermelho heart love red", group: 2 },
    Item { glyph: "💙", keywords: "coracao azul blue heart", group: 2 },
    Item { glyph: "💚", keywords: "coracao verde green heart", group: 2 },
    Item { glyph: "💛", keywords: "coracao amarelo yellow heart", group: 2 },
    Item { glyph: "💜", keywords: "coracao roxo purple heart", group: 2 },
    Item { glyph: "🔥", keywords: "fogo quente fire hot", group: 2 },
    Item { glyph: "⚡", keywords: "raio energia rapido lightning bolt fast", group: 2 },
    Item { glyph: "✨", keywords: "brilho magia sparkles shine", group: 2 },
    Item { glyph: "⭐", keywords: "estrela favorito star favorite", group: 2 },
    Item { glyph: "★", keywords: "estrela cheia star", group: 2 },
    Item { glyph: "✓", keywords: "check ok correto certo checkmark", group: 2 },
    Item { glyph: "✅", keywords: "check verde concluido done ok", group: 2 },
    Item { glyph: "✗", keywords: "x erro errado cross", group: 2 },
    Item { glyph: "❌", keywords: "erro cancelar x red cross", group: 2 },
    Item { glyph: "⚠️", keywords: "aviso alerta warning caution", group: 2 },
    Item { glyph: "ℹ️", keywords: "info informacao information", group: 2 },
    Item { glyph: "—", keywords: "travessao em dash hifen", group: 2 },
    Item { glyph: "–", keywords: "meio travessao en dash", group: 2 },
    Item { glyph: "…", keywords: "reticencias ellipsis tres pontos", group: 2 },
    Item { glyph: "•", keywords: "marcador ponto bullet dot", group: 2 },
    Item { glyph: "·", keywords: "ponto medio middle dot", group: 2 },
    Item { glyph: "©", keywords: "copyright direitos autorais", group: 2 },
    Item { glyph: "®", keywords: "registrado registered", group: 2 },
    Item { glyph: "™", keywords: "marca registrada trademark", group: 2 },
    Item { glyph: "§", keywords: "paragrafo secao section", group: 2 },
    Item { glyph: "€", keywords: "euro moeda currency", group: 2 },
    Item { glyph: "£", keywords: "libra pound moeda", group: 2 },
    Item { glyph: "¥", keywords: "iene yen moeda", group: 2 },
    Item { glyph: "«", keywords: "aspas francesas esquerda quote", group: 2 },
    Item { glyph: "»", keywords: "aspas francesas direita quote", group: 2 },
    Item { glyph: "°", keywords: "grau temperatura degree", group: 2 },
    // Setas e Matemática
    Item { glyph: "→", keywords: "seta direita arrow right", group: 3 },
    Item { glyph: "←", keywords: "seta esquerda arrow left", group: 3 },
    Item { glyph: "↑", keywords: "seta cima arrow up", group: 3 },
    Item { glyph: "↓", keywords: "seta baixo arrow down", group: 3 },
    Item { glyph: "↔", keywords: "seta dupla horizontal both", group: 3 },
    Item { glyph: "↕", keywords: "seta dupla vertical both", group: 3 },
    Item { glyph: "↗", keywords: "seta diagonal nordeste arrow", group: 3 },
    Item { glyph: "↘", keywords: "seta diagonal sudeste arrow", group: 3 },
    Item { glyph: "⇒", keywords: "implica seta dupla implies", group: 3 },
    Item { glyph: "×", keywords: "multiplicar vezes multiply times", group: 3 },
    Item { glyph: "÷", keywords: "dividir divisao divide", group: 3 },
    Item { glyph: "±", keywords: "mais ou menos plus minus", group: 3 },
    Item { glyph: "≠", keywords: "diferente not equal", group: 3 },
    Item { glyph: "≈", keywords: "aproximado approx", group: 3 },
    Item { glyph: "≤", keywords: "menor igual less equal", group: 3 },
    Item { glyph: "≥", keywords: "maior igual greater equal", group: 3 },
    Item { glyph: "∞", keywords: "infinito infinity", group: 3 },
    Item { glyph: "π", keywords: "pi matematica math", group: 3 },
    Item { glyph: "√", keywords: "raiz quadrada sqrt", group: 3 },
    Item { glyph: "∑", keywords: "somatorio sum", group: 3 },
    Item { glyph: "Δ", keywords: "delta variacao", group: 3 },
    Item { glyph: "µ", keywords: "micro mu", group: 3 },
    Item { glyph: "‰", keywords: "por mil permille", group: 3 },
    Item { glyph: "½", keywords: "meio fracao half", group: 3 },
    Item { glyph: "¼", keywords: "um quarto quarter", group: 3 },
    Item { glyph: "¾", keywords: "tres quartos three quarters", group: 3 },
    // Objetos
    Item { glyph: "🎉", keywords: "festa confete party tada celebrate", group: 4 },
    Item { glyph: "🚀", keywords: "foguete lancamento rocket launch", group: 4 },
    Item { glyph: "💡", keywords: "ideia lampada idea bulb", group: 4 },
    Item { glyph: "📌", keywords: "fixar pino pin", group: 4 },
    Item { glyph: "📎", keywords: "clipe anexo paperclip attach", group: 4 },
    Item { glyph: "📁", keywords: "pasta folder", group: 4 },
    Item { glyph: "📄", keywords: "documento arquivo file document", group: 4 },
    Item { glyph: "📝", keywords: "nota escrever memo note", group: 4 },
    Item { glyph: "📅", keywords: "calendario data calendar date", group: 4 },
    Item { glyph: "⏰", keywords: "alarme relogio clock timer", group: 4 },
    Item { glyph: "🔔", keywords: "sino aviso notificacao bell alert", group: 4 },
    Item { glyph: "🔒", keywords: "cadeado seguro lock security", group: 4 },
    Item { glyph: "🔑", keywords: "chave senha key password", group: 4 },
    Item { glyph: "⚙️", keywords: "engrenagem ajustes config gear settings", group: 4 },
    Item { glyph: "🛠️", keywords: "ferramentas tools wrench", group: 4 },
    Item { glyph: "💻", keywords: "notebook computador laptop pc", group: 4 },
    Item { glyph: "📱", keywords: "celular telefone phone mobile", group: 4 },
    Item { glyph: "🌐", keywords: "globo internet web globe", group: 4 },
    Item { glyph: "🎧", keywords: "fone musica audio headphones", group: 4 },
    Item { glyph: "🎬", keywords: "filme video cinema clapper", group: 4 },
    Item { glyph: "📷", keywords: "camera foto photo", group: 4 },
    Item { glyph: "☕", keywords: "cafe coffee", group: 4 },
    Item { glyph: "🎯", keywords: "alvo meta target goal", group: 4 },
    Item { glyph: "🐛", keywords: "bug erro inseto", group: 4 },
    Item { glyph: "🧪", keywords: "teste lab experimento test", group: 4 },
    Item { glyph: "📦", keywords: "pacote caixa package box", group: 4 },
];

#[derive(Default)]
struct RecentEmojis(Vec<String>);

impl Global for RecentEmojis {}

pub fn filter_items(group: usize, query: &str) -> Vec<usize> {
    let q = fold(query.trim());
    let terms: Vec<&str> = q.split_whitespace().collect();
    ITEMS
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            if terms.is_empty() {
                item.group == group
            } else {
                let hay = fold(item.keywords);
                terms.iter().all(|t| hay.contains(t) || item.glyph.contains(t))
            }
        })
        .map(|(i, _)| i)
        .collect()
}

fn center_x() -> f32 {
    win::screen().map_or(640., |s| s.left + s.width * 0.5)
}

pub fn toggle_at_center(cx: &mut App) {
    toggle(center_x(), cx);
}

pub fn toggle(x: f32, cx: &mut App) {
    let target = clips::foreground_hwnd();
    toggle_panel(Kind::Emoji, x, WIDTH, HEIGHT, cx, |window, cx| cx.new(|cx| Emoji::new(target, window, cx)));
}

pub struct Emoji {
    target: isize,
    search: Entity<InputState>,
    group: usize,
    focus: FocusHandle,
    _search: Subscription,
}

impl Emoji {
    pub fn new(target: isize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        close_when_left(window, cx);
        let search = text_field(t!("Buscar emoji ou símbolo"), window, cx);
        let _search = cx.observe(&search, |_, _, cx| cx.notify());
        let focus = cx.focus_handle();
        search.read(cx).focus_handle(cx).focus(window, cx);
        Self { target, search, group: 0, focus, _search }
    }

    fn insert(&self, glyph: String, cx: &mut App) {
        if !cx.has_global::<RecentEmojis>() {
            cx.set_global(RecentEmojis::default());
        }
        let recent = &mut cx.global_mut::<RecentEmojis>().0;
        recent.retain(|g| g != &glyph);
        recent.insert(0, glyph.clone());
        recent.truncate(MAX_RECENT);

        let target = self.target;
        let listener = clips::listener(cx);
        let owner = listener.as_ref().map_or(0, |l| l.owner().0 as isize);
        close_panel(cx);
        if listener.is_some() {
            cx.background_executor()
                .spawn(async move {
                    let _ = paste::paste_text(glyph, target, owner, listener.as_deref());
                })
                .detach();
        } else {
            cx.write_to_clipboard(ClipboardItem::new_string(glyph));
        }
    }
}

impl Render for Emoji {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let query = self.search.read(cx).value().to_string();
        let indices = filter_items(self.group, &query);
        let recent = cx.try_global::<RecentEmojis>().map(|r| r.0.clone()).unwrap_or_default();
        let this = cx.entity();

        let recent_bar = (query.trim().is_empty() && !recent.is_empty()).then(|| {
            h_flex().flex_wrap().gap(space::XXS).children(recent.into_iter().enumerate().map(|(i, glyph)| {
                let this = this.clone();
                let g = glyph.clone();
                Button::new(("emoji-rec", i), glyph).compact().on_click(move |_, _, cx| {
                    let g = g.clone();
                    this.update(cx, |view, cx| view.insert(g, cx));
                })
            }))
        });

        let grid = if indices.is_empty() {
            empty_state(kit::IconName::Search, t!("Nenhum resultado"), t!("Tente outra palavra."), cx).into_any_element()
        } else {
            ScrollArea::new(
                "emoji-scroll",
                h_flex().flex_wrap().gap(space::XS).children(indices.into_iter().map(|idx| {
                    let glyph = ITEMS[idx].glyph.to_string();
                    let this = this.clone();
                    Button::new(("emoji", idx), glyph.clone()).on_click(move |_, _, cx| {
                        let glyph = glyph.clone();
                        this.update(cx, |view, cx| view.insert(glyph, cx));
                    })
                })),
            )
            .into_any_element()
        };

        v_flex()
            .size_full()
            .p(space::MD)
            .gap(space::SM)
            .bg(p.window)
            .text_color(p.text)
            .track_focus(&self.focus)
            .on_key_down(|e, _, cx| {
                if e.keystroke.key == "escape" {
                    close_panel(cx);
                }
            })
            .child(search_field(&self.search, t!("Limpar"), cx))
            .child(
                Segmented::new(
                    "emoji-group",
                    [t!("Rostos"), t!("Gestos"), t!("Símbolos"), t!("Setas"), t!("Objetos")],
                    self.group,
                )
                .on_select(kit::adapt(cx.listener(|this, i: &usize, _, cx| {
                    this.group = *i;
                    cx.notify();
                }))),
            )
            .children(recent_bar.map(|b| v_flex().gap(space::XXS).child(typography::CAPTION.apply(div()).text_color(p.text_muted).child(t!("Recentes"))).child(b)))
            .child(div().flex_1().min_h_0().child(grid))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_finds_portuguese_and_english_keywords() {
        assert!(filter_items(0, "coracao").iter().any(|&i| ITEMS[i].glyph == "❤️"));
        assert!(filter_items(0, "rocket").iter().any(|&i| ITEMS[i].glyph == "🚀"));
        assert!(filter_items(0, "arrow right").iter().any(|&i| ITEMS[i].glyph == "→"));
        assert!(!filter_items(3, "").is_empty());
    }
}
