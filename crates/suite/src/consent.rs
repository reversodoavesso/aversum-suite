//! What a program asks for and only the user can allow: the question in the app's window, and what was answered before.
//!
//! The question names what the request is about. Between the question and the answer that may have changed, such as the recording that is
//! chosen, so it is looked at again before anything runs.

use gpui::{AnyElement, App, EntityId, IntoElement, ParentElement, Pixels, SharedString, Size, Styled, div};
use kit::{
    Dialog, Palette, prose,
    tokens::{radius, space, typography},
    v_flex,
};
use serde_json::Value;

use crate::{
    act::{Command, Risk},
    door::{No, Order},
};

/// After this many refusals in a row, nothing more is asked: a question that keeps coming back gets a yes from tiredness.
const PATIENCE: u8 = 3;
/// All of it is seen, or it is not asked.
const LINES: usize = 8;
const LONGEST: usize = 300;

pub(crate) struct Wanted {
    pub order: Order,
    pub command: &'static Command,
    /// What the user is shown, a line for each thing, whole.
    pub about: Vec<String>,
    /// Where in the app: [`Part::place`](crate::Part::place).
    pub place: Option<EntityId>,
    pub number: u64,
}

#[derive(Default)]
pub(crate) struct Consent {
    pub wanted: Option<Wanted>,
    /// Allowed for as long as the app is open: the same command about the same thing.
    always: Vec<(&'static str, Vec<String>)>,
    refused: u8,
    count: u64,
}

impl Consent {
    pub fn given(&self, command: &Command, about: &[String]) -> bool {
        !command.each && self.always.iter().any(|(name, what)| *name == command.name && what == about)
    }

    /// Why nothing can be asked now. `other` is a question of the app's own.
    pub fn closed(&self, other: bool) -> Option<No> {
        if self.refused >= PATIENCE {
            return Some(No("denied", format!("the user said no {PATIENCE} times in a row, and is not asked again until the app is opened anew. Do not close it for that")));
        }
        (other || self.wanted.is_some()).then(|| No("busy", "another question is on the screen. Nothing was done".into()))
    }

    /// The number of the question, to end it when its time is over.
    pub fn ask(&mut self, order: Order, command: &'static Command, about: Vec<String>, place: Option<EntityId>) -> u64 {
        self.count += 1;
        self.wanted = Some(Wanted { order, command, about, place, number: self.count });
        self.count
    }

    pub fn allow(&mut self, command: &'static Command, about: Vec<String>, always: bool) {
        self.refused = 0;
        if always && !command.each && !self.given(command, &about) {
            self.always.push((command.name, about));
        }
    }

    /// Whether the question on screen is this one.
    pub fn is(&self, number: u64) -> bool {
        self.wanted.as_ref().is_some_and(|w| w.number == number)
    }

    /// The question goes away with the agent that asked it.
    pub fn leave(&mut self) -> bool {
        self.wanted.take_if(|w| w.order.is_late()).is_some()
    }

    /// The app has a question of its own, which comes first.
    pub fn give_way(&mut self) {
        if let Some(w) = self.wanted.take() {
            w.order.refuse(No("busy", "the app is asking the user something else. Nothing was done".into()));
        }
    }

    pub fn deny(&mut self) {
        self.refused = self.refused.saturating_add(1);
        if let Some(w) = self.wanted.take() {
            w.order.refuse(No("denied", "the user said no. Do not ask again, nor look for another way".into()));
        }
    }

    /// The window of the question is gone, and nobody answered.
    pub fn lost(&mut self, number: u64) {
        if let Some(w) = self.wanted.take_if(|w| w.number == number) {
            w.order.refuse(No("closed", "the window of the question was closed. Nothing was done".into()));
        }
    }

    /// Looked at now and then: whether this question ended, because the agent that asked it left or because its time is over.
    pub fn over(&mut self, number: u64, until: std::time::Instant) -> bool {
        self.is(number) && (self.leave() || (std::time::Instant::now() >= until && self.expire(number)))
    }

    /// Nobody answered question `number`.
    pub fn expire(&mut self, number: u64) -> bool {
        let Some(w) = self.wanted.take_if(|w| w.number == number) else { return false };
        w.order.refuse(No("no-answer", "the user did not answer in two minutes. Nothing was done".into()));
        true
    }
}

pub(crate) fn changed() -> No {
    No("changed", "what it was about changed while the user was being asked. Nothing was done".into())
}

/// Whether a question shows this text whole and as it is. One that is typed or run for the user has to be.
pub fn shown_whole(text: &str) -> bool {
    plain(text) == text
}

pub(crate) fn too_many(count: usize) -> Option<No> {
    (count > LINES).then(|| No("too-many", format!("the user has to see everything this is about, and {count} lines are too many. Split it into requests of at most {LINES}")))
}

/// The height of a question's window around its lines, and of one line, at the usual text size.
const AROUND: f32 = 330.;
const LINE: f32 = 23.;
/// Where a line has room in the card of a [`Dialog`], whose widest is 420.
const BESIDES: f32 = 32. + 2. * 16. + 2. * 8.;

/// How high a window as wide as `width` has to be to show all of these lines at once. Rather more than less: what is below the edge would be
/// allowed without having been seen.
pub(crate) fn height_for(about: &[String], width: f32, scale: f32) -> f32 {
    let room = (width.min(420. + 32.) - BESIDES).max(60.);
    let lines = |text: &String| {
        let wide: f32 = plain(text).chars().map(|c| if c.is_ascii_uppercase() || "mw@%".contains(c) { 11. } else if c.is_ascii() { 7.6 } else { 14. }).sum();
        let lines = (wide * scale / room).ceil().max(1.);
        // It breaks before a word or a folder, and what is left of the line is lost.
        if lines > 1. || (text.contains('\\') && wide * scale > room * 0.8) { lines + 1. } else { lines }
    };
    (AROUND + LINE * about.iter().map(lines).sum::<f32>()) * scale
}

/// Whether a question about this is seen whole in a window of this size.
pub(crate) fn too_tall(about: &[String], view: Size<Pixels>, scale: f32) -> Option<No> {
    (!about.is_empty() && height_for(about, f32::from(view.width), scale) > f32::from(view.height))
        .then(|| No("too-many", "the user has to see everything this is about, and it does not fit in the window. Split it into smaller requests, or ask the user to enlarge the window".into()))
}

/// The arguments of an action, one to a line, for what has no better name. They are those the action understood: what else a request holds
/// is not shown, since it does nothing.
pub(crate) fn told(with: &Value) -> Vec<String> {
    fn lines(with: &Value, out: &mut Vec<String>) {
        match with {
            Value::Null => {}
            Value::Object(all) => all.values().for_each(|v| lines(v, out)),
            Value::Array(all) => all.iter().for_each(|v| lines(v, out)),
            Value::Bool(on) => out.push(crate::common::on_off(*on).into()),
            Value::String(text) => out.push(text.clone()),
            number => out.push(number.to_string()),
        }
    }
    let mut out = Vec::new();
    lines(with, &mut out);
    out
}

/// One thing as it can be shown, in one line: a name may come from a page, a calendar or a file, and must not write a question of its own
/// around it. Of a long one, both ends, since the end of a path says which file it is.
pub(crate) fn plain(text: &str) -> String {
    let seen = |c: &char| !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{61c}');
    let all: Vec<char> = text.chars().filter(seen).map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c }).collect();
    if all.len() <= LONGEST {
        return all.into_iter().collect();
    }
    let half = LONGEST / 2;
    all[..half].iter().chain(['…'].iter()).chain(&all[all.len() - half..]).collect()
}

/// The question. What happens on an answer is for the window that draws it.
pub(crate) fn question(wanted: &Wanted, app: SharedString, cx: &App) -> Dialog {
    let p = Palette::get(cx);
    let (text, danger) = match wanted.command.risk {
        Risk::Destructive(text) => (lang::say(text), true),
        Risk::Reaches(text) => (lang::say(text), false),
        Risk::Read | Risk::Change => ("", false),
    };
    let about = (!wanted.about.is_empty()).then(|| -> AnyElement {
        v_flex().p(space::SM).rounded(radius::SMALL).bg(p.selected)
            .children(wanted.about.iter().map(|l| typography::BODY.apply(div()).text_color(p.text).child(prose(plain(l)))))
            .into_any_element()
    });
    let hint = typography::CAPTION.apply(div()).text_color(p.text_muted).child(prose(t!("Só vale um clique ou uma tecla sua, neste computador.")));
    // Each question is a new one: it begins on the no, and what is pressed while it comes up does not count.
    let dialog = Dialog::new(("agent-question", wanted.number), tf!("Um agente pediu isto a {app}. Permitir?"), t!("Permitir"))
        .text(text)
        .content(v_flex().gap(space::SM).children(about).child(hint))
        .cancel(t!("Não permitir"))
        .by_hand();
    let dialog = if danger { dialog.danger() } else { dialog };
    if wanted.command.each { dialog } else { dialog.always(t!("Permitir até fechar o app")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const OPEN: Command = Command::reaches("open", "Opens", "?");
    const FILM: Command = Command::reaches("film", "Films", "?").each_time();
    const ERASE: Command = Command::destructive("erase", "Erases", "?");

    #[test]
    fn a_yes_for_good_is_only_for_what_may_have_one() {
        let (mut c, a, b) = (Consent::default(), vec!["a.txt".to_string()], vec!["b.txt".to_string()]);
        for command in [&OPEN, &FILM, &ERASE] {
            c.allow(command, a.clone(), true);
        }
        assert!(c.given(&OPEN, &a) && !c.given(&FILM, &a) && !c.given(&ERASE, &a));
        assert!(!c.given(&OPEN, &b), "another file is another question");
        let mut once = Consent::default();
        once.allow(&OPEN, a.clone(), false);
        assert!(!once.given(&OPEN, &a));
    }

    #[test]
    fn a_user_who_keeps_saying_no_is_left_alone() {
        let mut c = Consent::default();
        assert_eq!((c.closed(false), c.closed(true).map(|n| n.0)), (None, Some("busy")));
        c.deny();
        c.deny();
        c.allow(&OPEN, Vec::new(), false);
        for _ in 0..PATIENCE {
            assert_eq!(c.closed(false), None);
            c.deny();
        }
        assert_eq!(c.closed(false).map(|n| n.0), Some("denied"));
    }

    #[test]
    fn one_question_at_a_time_and_an_old_one_ends_only_itself() {
        let mut c = Consent::default();
        let (first, answer) = Order::made("open", Value::Null);
        let number = c.ask(first, &OPEN, Vec::new(), None);
        assert_eq!(c.closed(false).map(|n| n.0), Some("busy"));
        assert!(c.is(number) && !c.is(number + 1) && !c.leave());
        assert!(!c.expire(number + 1) && c.expire(number) && !c.expire(number));
        assert_eq!(answer.recv().unwrap().unwrap_err().0, "no-answer");
        assert_eq!(c.closed(false), None);
    }

    #[test]
    fn a_name_cannot_disguise_itself() {
        assert_eq!(plain("fatura\u{202e}fdp.exe\nOutra\u{200b} coisa"), "faturafdp.exe Outra coisa");
        assert!(shown_whole("dir /b") && !shown_whole("dir\u{202e}") && !shown_whole("a\nb") && !shown_whole(&"a".repeat(LONGEST + 1)));
        let long = format!(r"C:\{}\contrato.pdf", "x".repeat(900));
        let short = plain(&long);
        assert!(short.starts_with(r"C:\") && short.ends_with("contrato.pdf") && short.chars().count() == LONGEST + 1);
    }

    #[test]
    fn arguments_are_told_one_to_a_line() {
        assert_eq!(told(&json!({ "device": "Celular", "paths": ["1", "2"] })), ["Celular", "1", "2"]);
        assert_eq!((told(&Value::Null), told(&json!(4))), (Vec::new(), vec!["4".to_string()]));
        assert!(too_many(LINES).is_none() && too_many(LINES + 1).is_some());
    }
}
