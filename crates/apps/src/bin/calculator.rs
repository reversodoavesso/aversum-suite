//! Sums as they are written, with units and a history.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

use apps::calc::{self, Answer, Why};
use gpui::{ClipboardItem, InteractiveElement, KeyDownEvent, ScrollHandle, StatefulInteractiveElement, Subscription};
use kit::{InputEvent, Keypad, PadKey, Palette, figure, text_input, tokens::typography};
use serde::{Deserialize, Serialize};
use suite::prelude::*;

acts! {
    Key(usize),
    Recall(usize),
    Copy,
    Calculate { text: String },
    ClearHistory,
}

/// Sums kept in the history.
const KEPT: usize = 100;
const SIGNS: [&str; 6] = ["+", "-", "*", "/", "^", "%"];

enum Does {
    Type(&'static str),
    Clear,
    Erase,
    Equals,
}
use Does::{Clear, Equals, Erase, Type};

/// What a key writes, as the language does.
fn typed(text: &'static str) -> &'static str {
    match text {
        "," => calc::mark(),
        "raiz(" if !lang::is_native() => "sqrt(",
        text => text,
    }
}

#[rustfmt::skip]
const KEYS: [[(&str, &str, Does); 4]; 6] = [
    [("√", m!("Raiz quadrada"), Type("raiz(")), ("xʸ", m!("Elevado a"), Type("^")), ("%", m!("Por cento"), Type("%")), ("⌫", m!("Apagar"), Erase)],
    [("C", m!("Limpar"), Clear), ("(", m!("Abre parênteses"), Type("(")), (")", m!("Fecha parênteses"), Type(")")), ("÷", m!("Dividido por"), Type("/"))],
    [("7", "7", Type("7")), ("8", "8", Type("8")), ("9", "9", Type("9")), ("×", m!("Vezes"), Type("*"))],
    [("4", "4", Type("4")), ("5", "5", Type("5")), ("6", "6", Type("6")), ("−", m!("Menos"), Type("-"))],
    [("1", "1", Type("1")), ("2", "2", Type("2")), ("3", "3", Type("3")), ("+", m!("Mais"), Type("+"))],
    [("π", m!("Pi"), Type("pi")), ("0", "0", Type("0")), (",", m!("Vírgula"), Type(",")), ("=", m!("Igual"), Equals)],
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Sum {
    text: String,
    result: String,
}

/// Where the history is kept.
const FILE: &str = "calculator";

/// One at a time, so that two sums made in a hurry are both kept.
static KEEPING: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn add(history: &mut Vec<Sum>, sum: Sum) {
    if history.last() != Some(&sum) {
        history.push(sum);
        history.drain(..history.len().saturating_sub(KEPT));
    }
}

struct Calculator {
    field: Entity<InputState>,
    /// What the text is worth so far.
    now: Result<Answer, Why>,
    /// Shown while nothing is typed, and where a sum that starts with a sign goes on from.
    last: Option<Answer>,
    /// The text was asked for as it is, so what is wrong with it is told.
    asked: bool,
    /// The oldest first.
    history: Vec<Sum>,
    scroll: ScrollHandle,
    _typed: Subscription,
}

impl EventEmitter<Note> for Calculator {}

impl Calculator {
    fn typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.asked = false;
        let text = self.field.read(cx).value();
        if let Some(last) = self.last.take_if(|_| !text.is_empty())
            && SIGNS.contains(&&*text)
        {
            self.write(format!("{}{text}", calc::number(last.value, true)), window, cx);
        }
        self.now = calc::work_out(&self.field.read(cx).value());
        cx.notify();
    }

    fn write(&self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.field.update(cx, |f, cx| f.set_value(text, window, cx));
    }

    fn equals(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.field.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        match &self.now {
            Ok(answer) => {
                self.last = Some(*answer);
                let sum = Sum { text, result: answer.to_string() };
                add(&mut self.history, sum.clone());
                self.keep(cx, move |history| add(history, sum));
                self.scroll.scroll_to_bottom();
                self.write(String::new(), window, cx);
                self.now = Err(Why::Unfinished);
            }
            Err(_) => self.asked = true,
        }
        cx.notify();
    }

    /// Another window may have made sums too: they are changed as they are on the disk.
    fn keep(&self, cx: &mut Context<Self>, change: impl FnOnce(&mut Vec<Sum>) + Send + 'static) {
        let work = move || {
            let _one = KEEPING.lock().unwrap_or_else(|e| e.into_inner());
            suite::change_kept(FILE, change)
        };
        job(cx, work, |this, history, _| {
            this.history = history;
            this.scroll.scroll_to_bottom();
        });
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key == "escape" {
            self.clear(window, cx);
            cx.stop_propagation();
        }
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.last = None;
        self.write(String::new(), window, cx);
        self.typed(window, cx);
    }
}

impl Part for Calculator {
    type Act = Act;
    const INFO: Info = Info::app("calculator", m!("Calculadora"), IconName::Calculator, Group::Apps, 380., 620.)
        .step("4.12", "apps::calc, which the launcher uses too")
        .moves(&["key", "recall", "copy"])
        .commands(&[
            Command::read("calculate", "Works out a sum or a conversion, written as in Portuguese").with(r#"{"text":"3 km em milhas"}"#),
            Command::destructive("clear-history", "Forgets every sum", m!("As contas do histórico serão apagadas.")),
        ])
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = text_field(t!("Digite uma conta"), window, cx);
        field.update(cx, |f, cx| f.focus(window, cx));
        let _typed = cx.subscribe_in(&field, window, |this: &mut Self, _, e: &InputEvent, window, cx| match e {
            InputEvent::Change => this.typed(window, cx),
            InputEvent::PressEnter { .. } => this.equals(window, cx),
            InputEvent::Focus | InputEvent::Blur => {}
        });
        job(cx, || suite::kept::<Vec<Sum>>(FILE), |this, kept, _| {
            // A sum made meanwhile brings the whole history when it is kept.
            if this.history.is_empty() {
                this.history = kept;
                this.scroll.scroll_to_bottom();
            }
        });
        Self { field, now: Err(Why::Unfinished), last: None, asked: false, history: Vec::new(), scroll: ScrollHandle::new(), _typed }
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::Key(at) => {
                match KEYS.as_flattened().get(at).map(|k| &k.2) {
                    Some(Type(text)) => self.field.update(cx, |f, cx| f.insert(typed(text).to_string(), window, cx)),
                    Some(Erase) => {
                        let (text, at) = { let f = self.field.read(cx); (f.value(), f.cursor()) };
                        if let Some((start, _)) = text[..at].char_indices().next_back() {
                            self.write(format!("{}{}", &text[..start], &text[at..]), window, cx);
                            self.field.update(cx, |f, cx| f.set_selected_range(start..start, cx));
                            self.typed(window, cx);
                        }
                    }
                    Some(Clear) => self.clear(window, cx),
                    Some(Equals) => self.equals(window, cx),
                    None => {}
                }
                self.field.update(cx, |f, cx| f.focus(window, cx));
            }
            Act::Recall(at) => {
                if let Some(sum) = self.history.get(at) {
                    self.write(sum.text.clone(), window, cx);
                    self.typed(window, cx);
                    self.field.update(cx, |f, cx| f.focus(window, cx));
                }
            }
            Act::Copy => {
                if let Some(answer) = self.now.as_ref().ok().or(self.last.as_ref()) {
                    // Without the dots of the thousands, which other programs may read as decimals.
                    cx.write_to_clipboard(ClipboardItem::new_string(calc::number(answer.value, false)));
                }
            }
            Act::Calculate { text } => {
                let answer = calc::work_out(&text).map_err(|e| Refusal::Failed(e.to_string()))?;
                return Ok(serde_json::json!({ "text": answer.to_string(), "value": answer.value, "unit": answer.unit }));
            }
            Act::ClearHistory => {
                self.history.clear();
                self.keep(cx, Vec::clear);
            }
        }
        done()
    }
}

impl Render for Calculator {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let answer = self.now.as_ref().ok().or(self.last.as_ref()).map(Answer::to_string);
        let (text, ink) = match &answer {
            Some(text) => (text.clone(), p.text),
            None => ("0".into(), p.text_faint),
        };
        // Long results get smaller letters instead of losing digits.
        let size = match text.chars().count() { 0..=15 => 2.25, 16..=20 => 1.6, _ => 1.1 };
        let wrong = self.now.as_ref().err().filter(|_| self.asked).map(Why::to_string);
        let rows: Vec<_> = self.history.iter().enumerate().map(|(i, sum)| {
            ListRow::new(("sum", i), sum.result.clone()).subtitle(sum.text.clone()).on_click(press(cx, Act::Recall(i)))
        }).collect();
        let empty = rows.is_empty();
        let pad = KEYS.iter().enumerate().fold(Keypad::new("keys"), |pad, (r, keys)| {
            pad.row(keys.iter().map(|(label, name, does)| {
                PadKey::new(if *label == "," { calc::mark() } else { label }).name(lang::say(name)).kind(match does {
                    Equals => ButtonKind::Primary,
                    Type(t) if r > 1 && t.chars().all(|c| c.is_ascii_digit() || c == ',') => ButtonKind::Secondary,
                    _ => ButtonKind::Ghost,
                })
            }))
        });
        column()
            .capture_key_down(cx.listener(Self::key))
            .child(row()
                .child(div().flex_1().child(section_label(t!("Histórico"), cx)))
                .child(IconButton::new("clear-history", IconName::Trash, t!("Limpar o histórico")).disabled(empty).on_click(press(cx, Act::ClearHistory))))
            .child(v_flex().id("history").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll).children(rows)
                .when(empty, |d| d.child(muted(t!("As contas feitas aparecem aqui. Tente \u{201c}200 + 10%\u{201d}, \u{201c}3 km em milhas\u{201d} ou \u{201c}sen(30)\u{201d}, em graus."), cx))))
            .child(text_input(&self.field, cx))
            .child(row()
                .child(match wrong {
                    // In the place of the result, so that nothing moves.
                    Some(why) => h_flex().flex_1().min_w_0().h(kit::tokens::typography::DISPLAY.size * 1.2).child(typography::BODY.apply(div()).text_color(p.danger).child(why)),
                    None => figure(text).flex_1().min_w_0().overflow_hidden().text_size(gpui::rems(size)).text_color(ink),
                })
                .child(IconButton::new("copy", IconName::Copy, t!("Copiar o resultado")).disabled(answer.is_none()).on_click(press(cx, Act::Copy))))
            .child(div().h(px(264.)).flex_shrink_0().child(pad.on_press(pick(cx, Act::Key))))
    }
}

fn main() {
    suite::run::<Calculator>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<Calculator>().check)().unwrap();
    }

    #[test]
    fn what_the_keys_type_is_understood() {
        for (_, name, does) in KEYS.as_flattened() {
            let Type(text) = does else { continue };
            // Each one stands somewhere in a sum that has an answer.
            let sums = [format!("8{text}2"), format!("{text}4)"), format!("8{text}"), format!("(8{text}")];
            assert!(sums.iter().any(|s| calc::work_out(s).is_ok()), "{name}");
        }
    }

    #[test]
    fn the_history_has_an_end_and_no_sum_twice_in_a_row() {
        let sum = |n: usize| Sum { text: n.to_string(), result: n.to_string() };
        let mut all = Vec::new();
        (0..KEPT + 5).for_each(|n| add(&mut all, sum(n)));
        add(&mut all, sum(KEPT + 4));
        assert_eq!((all.len(), &all[0], all.last()), (KEPT, &sum(5), Some(&sum(KEPT + 4))));
    }
}
