//! Narrative engine of **Tablen Codex**: branching game dialogue that is edited
//! as a list and as a node graph, validated, play-tested inside the editor and
//! exchanged with writers as a plain-text script.
//!
//! The module is headless and keeps no hidden state: every function takes the
//! [`CodexDoc`] (or `&mut CodexDoc` for an edit) and returns plain values.
//! Entries are addressed by their index in `doc.dialogues`; links between
//! entries are stored by id (`DialogueEntry::next_id`, `DialogueChoice::next_id`)
//! and always resolve to the *first* entry that carries the id. An empty id is
//! never a valid target.
//!
//! # Model
//!
//! * An entry with `choices` branches and its `next_id` is ignored; an entry
//!   without choices continues through `next_id` and ends the conversation
//!   when it has none. A choice without `next_id` ends the conversation.
//! * `condition` (entry) hides the entry while it is false: a linear entry is
//!   skipped and the flow passes on to its `next_id`, a branching entry ends
//!   the conversation. `condition` (choice) hides the choice.
//! * `effects` run, in order, when the entry is entered (not when skipped).
//! * Conditions are formulas of `creative::formulas` (`gold >= 10`,
//!   `IF(met_captain, 1, rank > 2)`): a value further than `1e-12` from zero is
//!   true and a variable that was never set counts as `0`. Effects are
//!   `name = expr`, `name += expr`, `name -= expr`, `name *= expr`, `name /= expr`.
//!   An expression longer than [`MAX_EXPRESSION_CHARS`] or nested deeper than
//!   [`MAX_EXPRESSION_NESTING`] is rejected as an error instead of being evaluated.
//! * Entry points of the graph are the roots (no incoming link from another
//!   entry), the first entry of the document and every entry tagged
//!   [`START_TAG`]. An entry no entry point leads to is *unreachable*.
//!
//! # API tour
//!
//! ```text
//! list and inspector  add_entry, add_entry_after, duplicate_entry, delete_entry, move_entry,
//!                     rename_entry, set_field, add_choice, remove_choice, move_choice,
//!                     set_choice_field, link, unlink         (each returns what changed)
//! node graph          layout(doc) -> Vec<NodeLayout>, edges(doc) -> Vec<DialogueEdge>,
//!                     NodeLayout::position(origin, cell), layout_extent(&nodes)
//! problems panel      validate_graph(doc) -> Vec<DialogueIssue>   (error_messages for a plain list)
//! analysis            DialogueGraph::build(doc): successors, predecessors, roots, entry_points,
//!                     reachable_from, unreachable, dead_ends, cycles
//! variables panel     variables(doc), parse_effect, check_condition, validate_expression
//! play-test           DialogueRunner::start(doc, id, vars), then state / current / choices /
//!                     advance / choose / vars / transcript
//! script file         to_script(doc), parse_script(text)
//! exports             localisation_rows / localisation_csv / write_localisation_table,
//!                     statistics(doc), compile_dialogues(doc)
//!                     (`creative::gravora::compile_codex` embeds the last one and the issues)
//! ```
//!
//! A typical editor wires it like this: a mouse or key handler calls one edit
//! operation on the document held in a `creative::History<CodexDoc>` snapshot
//! (every operation reports whether anything changed, so unchanged documents
//! are not pushed), then the view recomputes `layout`, `edges` and
//! `validate_graph` from the new document. "Play from here" clones the
//! dialogue into a [`DialogueRunner`]; the runner never borrows the document,
//! so it can live next to it in the same view state, and it is `Clone`, so a
//! copy taken before each step gives a "step back" button. The play-test loop
//! is: show `current()`; in [`RunState::Line`] call `advance()`, in
//! [`RunState::Choice`] show `choices()` and call `choose(choice.index)`;
//! stop when `is_finished()` and tell `Finished`, `Stuck` and `StepLimit`
//! apart through `state()`. A condition or effect that fails at run time
//! counts as false / is skipped and is listed in `problems()`.
//!
//! # Script format
//!
//! `to_script` writes one block per entry, blocks separated by a blank line;
//! `parse_script` reads it back and `parse_script(&to_script(doc))` always
//! returns exactly `doc.dialogues`.
//!
//! ```text
//! [d02]
//! @if met_captain == 0
//! CAPTAIN: Who are you?
//! @do met_captain = 1
//! @do gold += 10
//! @tags intro, harbour
//! // Keep this one short.
//! * A friend. -> d03
//! * None of your business. -> d04 [if gold >= 10]
//! * (walk away)
//! ```
//!
//! Grammar, one item per line (lines are trimmed, blank lines are ignored):
//!
//! ```text
//! script  := { comment | entry }
//! comment := "//" text                     before the first entry: ignored
//! entry   := "[" id "]" { item }
//! item    := "@if" expr                    condition of the entry (at most one)
//!          | speaker ":" text              the line (at most one); the first unescaped ":" splits
//!          | text                          a line without ":" is narration (empty speaker)
//!          | "@do" effect                  one effect per line, order kept
//!          | "@tags" tag { "," tag }       several @tags lines add up; blank tags are dropped
//!          | "//" text                     one line of the entry notes, order kept
//!          | "*" text [ "->" id ] [ "[if" expr "]" ]      a choice, order kept
//!          | "->" id                       the next entry (at most one)
//! ```
//!
//! Lines end with `\n`, `\r\n` or a lone `\r`. The first characters decide
//! what a line is: `[`, `@`, `*`, `->` and `//` are reserved at the start of a
//! line, anything else is the spoken line. In a choice the *last* unescaped
//! `->` introduces the target, and a trailing `[if expr]` (the last unescaped
//! `[if` followed by a space, up to a final `]`) is the condition; it is also
//! accepted right before the arrow (`* text [if expr] -> id`). Items may come
//! in any order inside an entry; `to_script` writes them in the order of the
//! example above.
//!
//! Escapes, valid in every id, speaker, text, expression, tag and note:
//!
//! ```text
//! \\   backslash            \n  line break (multi-line text stays on one script line)
//! \r   carriage return      \t  tab
//! \s   space (needed only at the start or end of a value, which is trimmed otherwise)
//! \e   nothing (an explicitly empty value: `-> \e`, `[\e]`, `@tags \e`)
//! \u{1F600}  any character by code point
//! \:  \*  \[  \]  \@  \-  \>  \/  \,  ...   a backslash before ASCII punctuation keeps it literal
//! ```
//!
//! So a colon in a speaker name is `Dr\: Vey: Hello`, an arrow inside a choice
//! text is `* Go north -\> east -> d09`, a speaker starting with a reserved
//! character is `\*static*: ...`, a literal `[if` in a choice is `\[if`, and a
//! comma inside a tag is `\,`. The text after the first colon of a spoken line
//! is free: `:`, `->`, `*` and `[` need no escape there. Narration that
//! contains a colon or starts with a reserved character begins with a colon of
//! its own (`: He said: go.`, `: * * *`), which is how `to_script` always
//! writes narration. Any other backslash sequence is an error, as is a missing
//! id, target or expression; every error carries its 1-based line, and a
//! script with errors yields no entries at all.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bridge::CodexDoc;
use crate::formulas::eval_formula;
use crate::geom2d::Vec2;

pub use crate::bridge::{DialogueChoice, DialogueEntry};

// ---------------------------------------------------------------------------
// Conditions and effects
// ---------------------------------------------------------------------------

/// Distance from zero beyond which a condition value counts as true (same as `IF` in formulas).
const TRUTH_EPSILON: f64 = 1e-12;

/// Error of a condition or effect that cannot be parsed or evaluated.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExprError {
    /// Human-readable reason.
    pub message: String,
}

impl ExprError {
    fn new(message: impl Into<String>) -> Self {
        Self { message: message.into() }
    }
}

impl fmt::Display for ExprError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ExprError {}

/// Lists the variables an expression reads, in order of first appearance and without repeats.
///
/// Function names (an identifier followed by `(`) and built-in constants are not variables.
pub fn expression_variables(expr: &str) -> Vec<String> {
    let chars: Vec<char> = expr.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '"' || c == '\'' {
            // Words inside a quoted run are text, not variables.
            i += 1;
            while i < chars.len() && chars[i] != c {
                i += 1;
            }
            i += 1;
        } else if c.is_ascii_digit() || c == '.' {
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
        } else if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let mut after = i;
            while after < chars.len() && chars[after].is_whitespace() {
                after += 1;
            }
            if chars.get(after) == Some(&'(') {
                continue;
            }
            let name: String = chars[start..i].iter().collect();
            if seen.insert(name.clone()) && !is_builtin_constant(&name) {
                out.push(name);
            }
        } else {
            i += 1;
        }
    }
    out
}

/// True when the formula engine resolves `name` on its own, without any variable.
fn is_builtin_constant(name: &str) -> bool {
    eval_formula(name, &BTreeMap::new()).is_ok()
}

/// Longest expression, in characters, that is handed to the formula engine.
pub const MAX_EXPRESSION_CHARS: usize = 2048;

/// Deepest nesting of parentheses, longest run of signs and highest number of `^` in one expression.
pub const MAX_EXPRESSION_NESTING: usize = 32;

/// Refuses expressions that would make the recursive formula parser run out of stack.
fn check_expression_size(expr: &str) -> Result<(), ExprError> {
    let mut chars = 0usize;
    let mut depth = 0usize;
    let mut deepest = 0usize;
    let mut signs = 0usize;
    let mut longest_signs = 0usize;
    let mut carets = 0usize;
    for c in expr.chars() {
        chars += 1;
        match c {
            '(' => {
                depth += 1;
                deepest = deepest.max(depth);
                signs = 0;
            }
            ')' => {
                depth = depth.saturating_sub(1);
                signs = 0;
            }
            '+' | '-' => {
                signs += 1;
                longest_signs = longest_signs.max(signs);
            }
            '^' => {
                carets += 1;
                signs = 0;
            }
            _ if c.is_whitespace() => {}
            _ => signs = 0,
        }
    }
    if chars > MAX_EXPRESSION_CHARS {
        return Err(ExprError::new(format!("expression is longer than {MAX_EXPRESSION_CHARS} characters")));
    }
    if deepest > MAX_EXPRESSION_NESTING || longest_signs > MAX_EXPRESSION_NESTING || carets > MAX_EXPRESSION_NESTING {
        return Err(ExprError::new(format!("expression is nested deeper than {MAX_EXPRESSION_NESTING} levels")));
    }
    Ok(())
}

/// Evaluates a formula; a variable missing from `vars` counts as 0.
pub fn eval_expression(expr: &str, vars: &BTreeMap<String, f64>) -> Result<f64, ExprError> {
    check_expression_size(expr)?;
    let missing: Vec<String> = expression_variables(expr).into_iter().filter(|name| !vars.contains_key(name)).collect();
    let result = if missing.is_empty() {
        eval_formula(expr, vars)
    } else {
        let mut scope = vars.clone();
        for name in missing {
            scope.insert(name, 0.0);
        }
        eval_formula(expr, &scope)
    };
    match result {
        Ok(value) if value.is_finite() => Ok(value),
        Ok(_) => Err(ExprError::new("expression is not a finite number")),
        Err(e) => Err(ExprError::new(e.to_string())),
    }
}

/// Evaluates a condition: non-zero is true, an unknown variable counts as 0, a blank condition holds.
pub fn check_condition(expr: &str, vars: &BTreeMap<String, f64>) -> Result<bool, ExprError> {
    if expr.trim().is_empty() {
        return Ok(true);
    }
    Ok(eval_expression(expr, vars)?.abs() > TRUTH_EPSILON)
}

/// Checks that an expression is well formed without knowing the value of its variables.
///
/// The formula engine evaluates while it parses, so the expression is probed with three sets of
/// values (all 0, all 1, all different); it is rejected only when every probe fails.
pub fn validate_expression(expr: &str) -> Result<(), ExprError> {
    if expr.trim().is_empty() {
        return Err(ExprError::new("empty expression"));
    }
    check_expression_size(expr)?;
    let names = expression_variables(expr);
    let probes = if names.is_empty() { 1 } else { 3 };
    let mut first_error = None;
    for probe in 0..probes {
        let mut scope = BTreeMap::new();
        for (i, name) in names.iter().enumerate() {
            let value = match probe {
                0 => 0.0,
                1 => 1.0,
                _ => 2.0 + 1.5 * i as f64,
            };
            scope.insert(name.clone(), value);
        }
        match eval_formula(expr, &scope) {
            Ok(_) => return Ok(()),
            Err(e) => {
                if first_error.is_none() {
                    first_error = Some(ExprError::new(e.to_string()));
                }
            }
        }
    }
    Err(first_error.unwrap_or_else(|| ExprError::new("invalid expression")))
}

/// Assignment operator of an [`Effect`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EffectOp {
    /// `name = expr`
    Set,
    /// `name += expr`
    Add,
    /// `name -= expr`
    Sub,
    /// `name *= expr`
    Mul,
    /// `name /= expr`
    Div,
}

impl EffectOp {
    /// The operator as it is written in an effect, e.g. `+=`.
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Set => "=",
            Self::Add => "+=",
            Self::Sub => "-=",
            Self::Mul => "*=",
            Self::Div => "/=",
        }
    }
}

/// A parsed effect: `name op expr`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Effect {
    /// Variable that is written.
    pub name: String,
    /// How the value of `expr` is combined with the current value.
    pub op: EffectOp,
    /// Formula on the right-hand side.
    pub expr: String,
}

impl Effect {
    /// Applies the effect to `vars` and returns the new value; `vars` is untouched on error.
    ///
    /// A variable that was never set counts as 0, both as the target of `+=` and inside `expr`.
    pub fn apply(&self, vars: &mut BTreeMap<String, f64>) -> Result<f64, ExprError> {
        let rhs = eval_expression(&self.expr, vars)?;
        let current = vars.get(&self.name).copied().filter(|v| v.is_finite()).unwrap_or(0.0);
        let value = match self.op {
            EffectOp::Set => rhs,
            EffectOp::Add => current + rhs,
            EffectOp::Sub => current - rhs,
            EffectOp::Mul => current * rhs,
            EffectOp::Div => {
                if rhs.abs() < TRUTH_EPSILON {
                    return Err(ExprError::new("division by zero"));
                }
                current / rhs
            }
        };
        if !value.is_finite() {
            return Err(ExprError::new(format!("`{}` would not be a finite number", self.name)));
        }
        vars.insert(self.name.clone(), value);
        Ok(value)
    }

    /// Variables the effect reads: those of `expr`, plus the target for every operator but `=`.
    pub fn reads(&self) -> Vec<String> {
        let mut out = expression_variables(&self.expr);
        if self.op != EffectOp::Set && !out.contains(&self.name) {
            out.push(self.name.clone());
        }
        out
    }
}

impl fmt::Display for Effect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} {}", self.name, self.op.symbol(), self.expr)
    }
}

/// Splits an effect into target, operator and right-hand side without checking the formula.
fn split_effect(text: &str) -> Result<Effect, ExprError> {
    let s = text.trim();
    if s.is_empty() {
        return Err(ExprError::new("empty effect"));
    }
    let name_len = s.char_indices().find(|(_, c)| !(c.is_ascii_alphanumeric() || *c == '_')).map(|(i, _)| i).unwrap_or(s.len());
    let name = &s[..name_len];
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
        return Err(ExprError::new("effect must start with a variable name"));
    }
    let rest = s[name_len..].trim_start();
    let (op, op_len) = if rest.starts_with("==") {
        return Err(ExprError::new(format!("`==` compares; write `{name} = value` to assign")));
    } else if rest.starts_with("+=") {
        (EffectOp::Add, 2)
    } else if rest.starts_with("-=") {
        (EffectOp::Sub, 2)
    } else if rest.starts_with("*=") {
        (EffectOp::Mul, 2)
    } else if rest.starts_with("/=") {
        (EffectOp::Div, 2)
    } else if rest.starts_with('=') {
        (EffectOp::Set, 1)
    } else {
        return Err(ExprError::new(format!("expected `=`, `+=`, `-=`, `*=` or `/=` after `{name}`")));
    };
    let expr = rest[op_len..].trim();
    if expr.is_empty() {
        return Err(ExprError::new(format!("`{name} {}` has no value", op.symbol())));
    }
    Ok(Effect { name: name.to_owned(), op, expr: expr.to_owned() })
}

/// Parses `name = expr`, `name += expr`, `name -= expr`, `name *= expr` or `name /= expr`.
pub fn parse_effect(text: &str) -> Result<Effect, ExprError> {
    let effect = split_effect(text)?;
    validate_expression(&effect.expr)?;
    Ok(effect)
}

/// Where one variable is read and written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VariableUse {
    /// Variable name.
    pub name: String,
    /// Indices of the entries whose conditions or effects read it, ascending.
    pub read_by: Vec<usize>,
    /// Indices of the entries whose effects write it, ascending.
    pub written_by: Vec<usize>,
}

/// Lists every variable the dialogue reads or writes, sorted by name.
///
/// `gold += 10` both reads and writes `gold`. Effects that cannot be split are ignored.
pub fn variables(doc: &CodexDoc) -> Vec<VariableUse> {
    fn note(map: &mut BTreeMap<String, (Vec<usize>, Vec<usize>)>, name: String, entry: usize, write: bool) {
        let slot = map.entry(name).or_default();
        let list = if write { &mut slot.1 } else { &mut slot.0 };
        if list.last() != Some(&entry) {
            list.push(entry);
        }
    }
    let mut map: BTreeMap<String, (Vec<usize>, Vec<usize>)> = BTreeMap::new();
    for (i, entry) in doc.dialogues.iter().enumerate() {
        let conditions = entry.condition.iter().chain(entry.choices.iter().filter_map(|c| c.condition.as_ref()));
        for condition in conditions {
            for name in expression_variables(condition) {
                note(&mut map, name, i, false);
            }
        }
        for text in &entry.effects {
            let Ok(effect) = split_effect(text) else { continue };
            for name in effect.reads() {
                note(&mut map, name, i, false);
            }
            note(&mut map, effect.name, i, true);
        }
    }
    map.into_iter().map(|(name, (read_by, written_by))| VariableUse { name, read_by, written_by }).collect()
}

/// Names of the variables some condition or effect reads, sorted.
pub fn variables_read(doc: &CodexDoc) -> Vec<String> {
    variables(doc).into_iter().filter(|v| !v.read_by.is_empty()).map(|v| v.name).collect()
}

/// Names of the variables some effect writes, sorted.
pub fn variables_written(doc: &CodexDoc) -> Vec<String> {
    variables(doc).into_iter().filter(|v| !v.written_by.is_empty()).map(|v| v.name).collect()
}

// ---------------------------------------------------------------------------
// Graph analysis
// ---------------------------------------------------------------------------

/// Tag that marks an entry as an extra entry point of the dialogue graph.
pub const START_TAG: &str = "start";

/// The link an edge travels through, also used to name a link slot in [`link`] and [`unlink`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum EdgeKind {
    /// The `next_id` of a linear entry.
    Next,
    /// The target of the choice with this index.
    Choice(usize),
}

/// A resolved link between two entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DialogueEdge {
    /// Index of the entry the link starts from.
    pub from: usize,
    /// Index of the entry the link leads to.
    pub to: usize,
    /// Which link of `from` this is.
    pub kind: EdgeKind,
}

/// Index of the first entry with this id; an empty id never matches.
pub fn find_entry(doc: &CodexDoc, id: &str) -> Option<usize> {
    if id.trim().is_empty() {
        return None;
    }
    doc.dialogues.iter().position(|e| e.id == id)
}

/// The links of a document resolved to entry indices, built once and queried many times.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogueGraph {
    ids: HashMap<String, usize>,
    edges: Vec<DialogueEdge>,
    successors: Vec<Vec<usize>>,
    predecessors: Vec<Vec<usize>>,
    start_tagged: Vec<bool>,
}

impl DialogueGraph {
    /// Resolves every link of the document; broken links simply produce no edge.
    pub fn build(doc: &CodexDoc) -> Self {
        let entries = &doc.dialogues;
        let n = entries.len();
        let mut ids: HashMap<String, usize> = HashMap::with_capacity(n);
        for (i, entry) in entries.iter().enumerate() {
            if !entry.id.trim().is_empty() {
                ids.entry(entry.id.clone()).or_insert(i);
            }
        }
        let mut edges = Vec::new();
        for (i, entry) in entries.iter().enumerate() {
            if entry.choices.is_empty() {
                if let Some(to) = entry.next_id.as_ref().and_then(|id| ids.get(id).copied()) {
                    edges.push(DialogueEdge { from: i, to, kind: EdgeKind::Next });
                }
            } else {
                for (c, choice) in entry.choices.iter().enumerate() {
                    if let Some(to) = choice.next_id.as_ref().and_then(|id| ids.get(id).copied()) {
                        edges.push(DialogueEdge { from: i, to, kind: EdgeKind::Choice(c) });
                    }
                }
            }
        }
        let mut successors = vec![Vec::new(); n];
        let mut predecessors: Vec<Vec<usize>> = vec![Vec::new(); n];
        // `stamp[to] == from + 1` means the pair is already recorded (edges come grouped by `from`).
        let mut stamp = vec![0usize; n];
        for edge in &edges {
            if stamp[edge.to] != edge.from + 1 {
                stamp[edge.to] = edge.from + 1;
                successors[edge.from].push(edge.to);
                predecessors[edge.to].push(edge.from);
            }
        }
        let start_tagged = entries.iter().map(|e| e.tags.iter().any(|t| t == START_TAG)).collect();
        Self { ids, edges, successors, predecessors, start_tagged }
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.successors.len()
    }

    /// True when the document has no dialogue entry.
    pub fn is_empty(&self) -> bool {
        self.successors.is_empty()
    }

    /// Index of the entry a link to `id` resolves to.
    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.ids.get(id).copied()
    }

    /// Every resolved link, ordered by source entry and then by choice index.
    pub fn edges(&self) -> &[DialogueEdge] {
        &self.edges
    }

    /// Entries `index` leads to, without repeats, in link order; empty when out of range.
    pub fn successors(&self, index: usize) -> &[usize] {
        self.successors.get(index).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Entries that lead to `index`, ascending; empty when out of range.
    pub fn predecessors(&self, index: usize) -> &[usize] {
        self.predecessors.get(index).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Entries no other entry links to, ascending.
    pub fn roots(&self) -> Vec<usize> {
        (0..self.len()).filter(|&i| self.predecessors[i].iter().all(|&p| p == i)).collect()
    }

    /// Where a conversation can start: roots, the first entry and entries tagged [`START_TAG`], ascending.
    pub fn entry_points(&self) -> Vec<usize> {
        (0..self.len())
            .filter(|&i| i == 0 || self.start_tagged[i] || self.predecessors[i].iter().all(|&p| p == i))
            .collect()
    }

    /// Entries that can be reached from `start`, itself included, ascending; empty when out of range.
    pub fn reachable_from(&self, start: usize) -> Vec<usize> {
        if start >= self.len() {
            return Vec::new();
        }
        let mask = self.reach_mask(&[start]);
        (0..self.len()).filter(|&i| mask[i]).collect()
    }

    /// Entries no entry point leads to, ascending.
    pub fn unreachable(&self) -> Vec<usize> {
        let mask = self.reach_mask(&self.entry_points());
        (0..self.len()).filter(|&i| !mask[i]).collect()
    }

    /// Entries without any resolved outgoing link, where a conversation ends, ascending.
    pub fn dead_ends(&self) -> Vec<usize> {
        (0..self.len()).filter(|&i| self.successors[i].is_empty()).collect()
    }

    /// Loops of the graph: every group of entries that can all reach each other, and every entry
    /// linking to itself. Each group is ascending and the groups are ordered by their first entry.
    pub fn cycles(&self) -> Vec<Vec<usize>> {
        let mut out: Vec<Vec<usize>> = self
            .components()
            .into_iter()
            .filter(|members| members.len() > 1 || members.first().is_some_and(|&m| self.successors[m].contains(&m)))
            .collect();
        out.sort();
        out
    }

    /// Lays the graph out in columns and rows; see [`layout`].
    pub fn layout(&self) -> Vec<NodeLayout> {
        let n = self.len();
        let entry_points = self.entry_points();
        let reachable = self.reach_mask(&entry_points);

        // Depth-first start order: roots, the other entry points, then one entry per group of
        // unreachable entries nothing else leads into, then whatever is left.
        let mut starts = self.roots();
        starts.extend(entry_points);
        let components = self.components();
        let mut component_of = vec![0usize; n];
        for (c, members) in components.iter().enumerate() {
            for &m in members {
                component_of[m] = c;
            }
        }
        let mut sources: Vec<usize> = components
            .iter()
            .enumerate()
            .filter(|(c, members)| members.iter().all(|&m| self.predecessors[m].iter().all(|&p| component_of[p] == *c)))
            .filter_map(|(_, members)| members.first().copied())
            .collect();
        sources.sort_unstable();
        starts.extend(sources);
        starts.extend(0..n);

        let mut visited = vec![false; n];
        let mut on_stack = vec![false; n];
        let mut first_child: Vec<Option<usize>> = vec![None; n];
        let mut back: Vec<Vec<bool>> = self.successors.iter().map(|s| vec![false; s.len()]).collect();
        let mut row = vec![0usize; n];
        let mut next_row = 0usize;
        let mut finished: Vec<usize> = Vec::with_capacity(n);
        let mut stack: Vec<(usize, usize)> = Vec::new();
        for start in starts {
            if visited[start] {
                continue;
            }
            visited[start] = true;
            on_stack[start] = true;
            stack.push((start, 0));
            while let Some(&(u, k)) = stack.last() {
                if let Some(&v) = self.successors[u].get(k) {
                    if let Some(top) = stack.last_mut() {
                        top.1 += 1;
                    }
                    if !visited[v] {
                        visited[v] = true;
                        on_stack[v] = true;
                        if first_child[u].is_none() {
                            first_child[u] = Some(v);
                        }
                        stack.push((v, 0));
                    } else if on_stack[v] {
                        back[u][k] = true;
                    }
                } else {
                    stack.pop();
                    on_stack[u] = false;
                    row[u] = match first_child[u] {
                        Some(child) => row[child],
                        None => {
                            next_row += 1;
                            next_row - 1
                        }
                    };
                    finished.push(u);
                }
            }
        }

        // Longest path over the links that do not close a loop, in topological order.
        let mut column = vec![0usize; n];
        for &u in finished.iter().rev() {
            for (k, &v) in self.successors[u].iter().enumerate() {
                if !back[u][k] && reachable[u] == reachable[v] {
                    column[v] = column[v].max(column[u] + 1);
                }
            }
        }
        (0..n).map(|i| NodeLayout { entry_index: i, column: column[i], row: row[i], reachable: reachable[i] }).collect()
    }

    /// Marks everything reachable from `starts`.
    fn reach_mask(&self, starts: &[usize]) -> Vec<bool> {
        let mut mask = vec![false; self.len()];
        let mut queue: Vec<usize> = Vec::new();
        for &s in starts {
            if s < mask.len() && !mask[s] {
                mask[s] = true;
                queue.push(s);
            }
        }
        while let Some(u) = queue.pop() {
            for &v in &self.successors[u] {
                if !mask[v] {
                    mask[v] = true;
                    queue.push(v);
                }
            }
        }
        mask
    }

    /// Strongly connected components (iterative Tarjan), each sorted ascending.
    fn components(&self) -> Vec<Vec<usize>> {
        const UNSEEN: usize = usize::MAX;
        let n = self.len();
        let mut order = vec![UNSEEN; n];
        let mut low = vec![0usize; n];
        let mut on_stack = vec![false; n];
        let mut stack: Vec<usize> = Vec::new();
        let mut call: Vec<(usize, usize)> = Vec::new();
        let mut counter = 0usize;
        let mut out = Vec::new();
        for start in 0..n {
            if order[start] != UNSEEN {
                continue;
            }
            order[start] = counter;
            low[start] = counter;
            counter += 1;
            stack.push(start);
            on_stack[start] = true;
            call.push((start, 0));
            while let Some(&(v, pos)) = call.last() {
                if let Some(&w) = self.successors[v].get(pos) {
                    if let Some(top) = call.last_mut() {
                        top.1 += 1;
                    }
                    if order[w] == UNSEEN {
                        order[w] = counter;
                        low[w] = counter;
                        counter += 1;
                        stack.push(w);
                        on_stack[w] = true;
                        call.push((w, 0));
                    } else if on_stack[w] {
                        low[v] = low[v].min(order[w]);
                    }
                } else {
                    call.pop();
                    if let Some(&(parent, _)) = call.last() {
                        low[parent] = low[parent].min(low[v]);
                    }
                    if low[v] == order[v] {
                        let mut members = Vec::new();
                        while let Some(w) = stack.pop() {
                            on_stack[w] = false;
                            members.push(w);
                            if w == v {
                                break;
                            }
                        }
                        members.sort_unstable();
                        out.push(members);
                    }
                }
            }
        }
        out
    }
}

/// Every resolved link of the document, ordered by source entry and then by choice index.
pub fn edges(doc: &CodexDoc) -> Vec<DialogueEdge> {
    DialogueGraph::build(doc).edges
}

// ---------------------------------------------------------------------------
// Graph layout
// ---------------------------------------------------------------------------

/// Grid cell of one entry in the node-graph view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NodeLayout {
    /// Index of the entry in `doc.dialogues`.
    pub entry_index: usize,
    /// Depth: the longest chain of links from an entry point, ignoring links that close a loop.
    pub column: usize,
    /// Row; no two entries share a cell.
    pub row: usize,
    /// False for entries no entry point leads to; those rows come after all the others.
    pub reachable: bool,
}

impl NodeLayout {
    /// Top-left corner of the node for a grid that starts at `origin` with cells of size `cell`.
    pub fn position(&self, origin: Vec2, cell: Vec2) -> Vec2 {
        let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
        Vec2::new(
            clean(origin.x) + self.column as f32 * clean(cell.x),
            clean(origin.y) + self.row as f32 * clean(cell.y),
        )
    }
}

/// Layered layout of the dialogue graph: one [`NodeLayout`] per entry, in entry order.
///
/// The graph is walked depth-first from the roots (then the other entry points) following links
/// in order. A link back to an entry still being walked closes a loop and is ignored for depth;
/// `column` is the longest remaining path from an entry point, so every other link points to a
/// higher column. An entry takes the row of the first entry it discovers, which keeps a chain on
/// one line; an entry that discovers nothing opens a new row. Unreachable entries are laid out the
/// same way afterwards, in rows below everything reachable and with columns counted among
/// themselves. The result depends only on the document.
pub fn layout(doc: &CodexDoc) -> Vec<NodeLayout> {
    DialogueGraph::build(doc).layout()
}

/// Number of columns and rows a layout spans.
pub fn layout_extent(nodes: &[NodeLayout]) -> (usize, usize) {
    let columns = nodes.iter().map(|n| n.column + 1).max().unwrap_or(0);
    let rows = nodes.iter().map(|n| n.row + 1).max().unwrap_or(0);
    (columns, rows)
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

/// How serious a [`DialogueIssue`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// The dialogue is broken and will misbehave in game.
    Error,
    /// Probably a mistake.
    Warning,
    /// Worth knowing, often intended.
    Info,
}

/// Stable machine-readable kind of a [`DialogueIssue`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IssueCode {
    /// An entry has an empty id.
    EmptyId,
    /// An id is used by an earlier entry too.
    DuplicateId,
    /// An entry has no line text.
    EmptyLine,
    /// `next_id` names no entry.
    BrokenNext,
    /// A choice target names no entry.
    BrokenChoiceTarget,
    /// An entry or choice condition is not a valid formula.
    BadCondition,
    /// An effect is not `name op expr` with a valid formula.
    BadEffect,
    /// An entry has both choices and `next_id`; the latter is ignored.
    ChoicesAndNext,
    /// A choice has no text.
    EmptyChoice,
    /// No entry point leads to the entry.
    Unreachable,
    /// A loop that can never be left once entered.
    EndlessLoop,
    /// A loop that has a way out.
    Cycle,
    /// A variable is read but no effect ever writes it.
    UnsetVariable,
}

impl IssueCode {
    /// Every code, in the order `validate_graph` reports them for one entry.
    pub const ALL: [IssueCode; 13] = [
        Self::EmptyId,
        Self::DuplicateId,
        Self::EmptyLine,
        Self::BrokenNext,
        Self::ChoicesAndNext,
        Self::BadCondition,
        Self::BadEffect,
        Self::EmptyChoice,
        Self::BrokenChoiceTarget,
        Self::Unreachable,
        Self::EndlessLoop,
        Self::Cycle,
        Self::UnsetVariable,
    ];

    /// Kebab-case name, the same string the code serializes to.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::EmptyId => "empty-id",
            Self::DuplicateId => "duplicate-id",
            Self::EmptyLine => "empty-line",
            Self::BrokenNext => "broken-next",
            Self::BrokenChoiceTarget => "broken-choice-target",
            Self::BadCondition => "bad-condition",
            Self::BadEffect => "bad-effect",
            Self::ChoicesAndNext => "choices-and-next",
            Self::EmptyChoice => "empty-choice",
            Self::Unreachable => "unreachable",
            Self::EndlessLoop => "endless-loop",
            Self::Cycle => "cycle",
            Self::UnsetVariable => "unset-variable",
        }
    }

    /// Severity every issue with this code has.
    pub fn severity(self) -> Severity {
        match self {
            Self::EmptyId | Self::DuplicateId | Self::EmptyLine | Self::BrokenNext | Self::BrokenChoiceTarget | Self::BadCondition | Self::BadEffect => Severity::Error,
            Self::ChoicesAndNext | Self::EmptyChoice | Self::Unreachable | Self::EndlessLoop => Severity::Warning,
            Self::Cycle | Self::UnsetVariable => Severity::Info,
        }
    }
}

impl fmt::Display for IssueCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One finding of [`validate_graph`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialogueIssue {
    /// How serious it is; always `code.severity()`.
    pub severity: Severity,
    /// Machine-readable kind.
    pub code: IssueCode,
    /// Index of the entry concerned, unambiguous even with empty or duplicate ids.
    pub entry_index: usize,
    /// Id of that entry.
    pub entry_id: String,
    /// Index of the choice concerned, when the issue is about one choice.
    pub choice_index: Option<usize>,
    /// Sentence for the problems panel.
    pub message: String,
}

/// Checks the whole dialogue and reports every finding.
///
/// Order: ids and lines of every entry, then links, conditions, effects and choices of every
/// entry, then graph findings (unreachable entries, loops, variables never set).
pub fn validate_graph(doc: &CodexDoc) -> Vec<DialogueIssue> {
    let entries = &doc.dialogues;
    let mut issues: Vec<DialogueIssue> = Vec::new();
    let mut push = |code: IssueCode, entry_index: usize, choice_index: Option<usize>, message: String| {
        let entry_id = entries.get(entry_index).map(|e| e.id.clone()).unwrap_or_default();
        issues.push(DialogueIssue { severity: code.severity(), code, entry_index, entry_id, choice_index, message });
    };

    let mut known: BTreeSet<&str> = BTreeSet::new();
    for (i, entry) in entries.iter().enumerate() {
        if entry.id.trim().is_empty() {
            push(IssueCode::EmptyId, i, None, "dialogue entry has empty id".to_owned());
            continue;
        }
        if !known.insert(entry.id.as_str()) {
            push(IssueCode::DuplicateId, i, None, format!("duplicate dialogue id `{}`", entry.id));
        }
        if entry.line.trim().is_empty() {
            push(IssueCode::EmptyLine, i, None, format!("dialogue `{}` has empty line", entry.id));
        }
    }

    for (i, entry) in entries.iter().enumerate() {
        let id = &entry.id;
        if let Some(next) = &entry.next_id {
            if !known.contains(next.as_str()) {
                push(IssueCode::BrokenNext, i, None, format!("dialogue `{id}` references missing next_id `{next}`"));
            }
            if !entry.choices.is_empty() {
                push(IssueCode::ChoicesAndNext, i, None, format!("dialogue `{id}` has both choices and next_id `{next}`; next_id is ignored"));
            }
        }
        if let Some(condition) = entry.condition.as_deref().filter(|c| !c.trim().is_empty())
            && let Err(e) = validate_expression(condition)
        {
            push(IssueCode::BadCondition, i, None, format!("dialogue `{id}` has invalid condition `{condition}`: {e}"));
        }
        for effect in &entry.effects {
            if let Err(e) = parse_effect(effect) {
                push(IssueCode::BadEffect, i, None, format!("dialogue `{id}` has invalid effect `{effect}`: {e}"));
            }
        }
        for (c, choice) in entry.choices.iter().enumerate() {
            let number = c + 1;
            if choice.text.trim().is_empty() {
                push(IssueCode::EmptyChoice, i, Some(c), format!("dialogue `{id}` choice {number} has empty text"));
            }
            if let Some(target) = &choice.next_id
                && !known.contains(target.as_str())
            {
                push(IssueCode::BrokenChoiceTarget, i, Some(c), format!("dialogue `{id}` choice {number} references missing target `{target}`"));
            }
            if let Some(condition) = choice.condition.as_deref().filter(|c| !c.trim().is_empty())
                && let Err(e) = validate_expression(condition)
            {
                push(IssueCode::BadCondition, i, Some(c), format!("dialogue `{id}` choice {number} has invalid condition `{condition}`: {e}"));
            }
        }
    }

    let graph = DialogueGraph::build(doc);
    for i in graph.unreachable() {
        push(IssueCode::Unreachable, i, None, format!("dialogue `{}` cannot be reached from any entry point", entries[i].id));
    }
    for members in graph.cycles() {
        let Some(&first) = members.first() else { continue };
        // A loop has a way out when one of its choices ends the conversation or leaves the loop,
        // or when a branching entry carries a condition (a false one ends the conversation).
        let has_exit = members.iter().any(|&m| {
            let entry = &entries[m];
            let conditional_branch = !entry.choices.is_empty() && entry.condition.as_deref().is_some_and(|c| !c.trim().is_empty());
            conditional_branch
                || entry.choices.iter().any(|choice| match choice.next_id.as_deref().and_then(|id| graph.index_of(id)) {
                    Some(target) => members.binary_search(&target).is_err(),
                    None => true,
                })
        });
        let names = members.iter().map(|&m| entries[m].id.as_str()).collect::<Vec<_>>().join(", ");
        if has_exit {
            push(IssueCode::Cycle, first, None, format!("dialogue `{}` is in a loop ({names})", entries[first].id));
        } else {
            push(IssueCode::EndlessLoop, first, None, format!("dialogue `{}` is in a loop with no way out ({names})", entries[first].id));
        }
    }
    for variable in variables(doc) {
        if let Some(&reader) = variable.read_by.first()
            && variable.written_by.is_empty()
        {
            push(IssueCode::UnsetVariable, reader, None, format!("variable `{}` is read by dialogue `{}` but never set by an effect", variable.name, entries[reader].id));
        }
    }
    issues
}

/// Messages of the error-level findings of [`validate_graph`], in the same order.
pub fn error_messages(doc: &CodexDoc) -> Vec<String> {
    validate_graph(doc).into_iter().filter(|issue| issue.severity == Severity::Error).map(|issue| issue.message).collect()
}

// ---------------------------------------------------------------------------
// Play-test runner
// ---------------------------------------------------------------------------

/// Number of entries a [`DialogueRunner`] visits before it stops with [`RunState::StepLimit`].
pub const DEFAULT_STEP_LIMIT: usize = 10_000;

/// What a [`DialogueRunner`] is waiting for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RunState {
    /// A linear entry is on screen; `advance` continues.
    Line,
    /// A branching entry is on screen; `choose` continues.
    Choice,
    /// The conversation ended.
    Finished,
    /// A branching entry is on screen but none of its choices passes its condition.
    Stuck,
    /// The step limit was reached; the run was stopped instead of looping forever.
    StepLimit,
}

/// One row of the play-test transcript.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TranscriptEvent {
    /// An entry was entered and its line shown.
    Line {
        /// Index of the entry.
        entry_index: usize,
        /// Id of the entry.
        entry_id: String,
        /// Speaker of the line.
        speaker: String,
        /// Text of the line.
        text: String,
    },
    /// The player picked a choice.
    Choice {
        /// Index of the branching entry.
        entry_index: usize,
        /// Index of the choice inside that entry.
        choice_index: usize,
        /// Text of the choice.
        text: String,
    },
}

/// A choice the player can pick right now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvailableChoice {
    /// Index of the choice inside the entry: the value to pass to `choose`.
    pub index: usize,
    /// Text of the choice.
    pub text: String,
    /// Id of the entry it leads to; `None` ends the conversation.
    pub next_id: Option<String>,
}

/// Why a [`DialogueRunner`] call was refused; the runner is left unchanged.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunError {
    /// No entry has the id the run should start from.
    UnknownEntry(String),
    /// The run is over (`Finished`, `Stuck` on `advance`, or `StepLimit`).
    Finished,
    /// `advance` was called while a choice is expected.
    NotAtLine,
    /// `choose` was called while a linear entry is on screen.
    NotAtChoice,
    /// The entry has no choice with this index.
    NoSuchChoice(usize),
    /// The choice exists but its condition does not hold.
    ChoiceUnavailable(usize),
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownEntry(id) => write!(f, "no dialogue entry has id `{id}`"),
            Self::Finished => f.write_str("the conversation is over"),
            Self::NotAtLine => f.write_str("a choice is expected, not advance"),
            Self::NotAtChoice => f.write_str("the current entry has no choices"),
            Self::NoSuchChoice(i) => write!(f, "the current entry has no choice {i}"),
            Self::ChoiceUnavailable(i) => write!(f, "choice {i} is not available"),
        }
    }
}

impl std::error::Error for RunError {}

/// Plays a dialogue step by step, the way the game would, for the editor's play-test.
///
/// The runner works on its own copy of the entries, so later edits of the document do not affect
/// a run in progress and the runner can be stored next to the document.
#[derive(Clone, Debug)]
pub struct DialogueRunner {
    entries: Vec<DialogueEntry>,
    ids: HashMap<String, usize>,
    vars: BTreeMap<String, f64>,
    current: Option<usize>,
    available: Vec<usize>,
    state: RunState,
    steps: usize,
    max_steps: usize,
    transcript: Vec<TranscriptEvent>,
    problems: Vec<String>,
}

impl DialogueRunner {
    /// Starts a run at the entry with `entry_id`, with [`DEFAULT_STEP_LIMIT`].
    pub fn start(doc: &CodexDoc, entry_id: &str, initial_vars: BTreeMap<String, f64>) -> Result<Self, RunError> {
        Self::start_with_limit(doc, entry_id, initial_vars, DEFAULT_STEP_LIMIT)
    }

    /// Starts a run that visits at most `max_steps` entries (entered or skipped).
    pub fn start_with_limit(doc: &CodexDoc, entry_id: &str, initial_vars: BTreeMap<String, f64>, max_steps: usize) -> Result<Self, RunError> {
        let entries = doc.dialogues.clone();
        let mut ids: HashMap<String, usize> = HashMap::with_capacity(entries.len());
        for (i, entry) in entries.iter().enumerate() {
            if !entry.id.trim().is_empty() {
                ids.entry(entry.id.clone()).or_insert(i);
            }
        }
        if !ids.contains_key(entry_id) {
            return Err(RunError::UnknownEntry(entry_id.to_owned()));
        }
        let mut problems = Vec::new();
        let mut vars = initial_vars;
        for (name, value) in vars.iter_mut() {
            if !value.is_finite() {
                problems.push(format!("initial variable `{name}` is not a finite number; using 0"));
                *value = 0.0;
            }
        }
        let mut runner = Self {
            entries,
            ids,
            vars,
            current: None,
            available: Vec::new(),
            state: RunState::Finished,
            steps: 0,
            max_steps,
            transcript: Vec::new(),
            problems,
        };
        runner.follow(None, Some(entry_id.to_owned()));
        Ok(runner)
    }

    /// What the runner is waiting for.
    pub fn state(&self) -> RunState {
        self.state
    }

    /// The entry on screen; `None` once the run finished or hit the step limit.
    pub fn current(&self) -> Option<&DialogueEntry> {
        self.current.and_then(|i| self.entries.get(i))
    }

    /// Index of the entry on screen in the document the run was started from.
    pub fn current_index(&self) -> Option<usize> {
        self.current
    }

    /// The choices of the current entry whose condition holds, each with its original index.
    pub fn choices(&self) -> Vec<AvailableChoice> {
        let Some(entry) = self.current() else { return Vec::new() };
        self.available
            .iter()
            .filter_map(|&i| entry.choices.get(i).map(|c| AvailableChoice { index: i, text: c.text.clone(), next_id: c.next_id.clone() }))
            .collect()
    }

    /// Leaves a linear entry through its `next_id`; returns the new state.
    pub fn advance(&mut self) -> Result<RunState, RunError> {
        match self.state {
            RunState::Line => {}
            RunState::Choice => return Err(RunError::NotAtLine),
            RunState::Finished | RunState::Stuck | RunState::StepLimit => return Err(RunError::Finished),
        }
        let Some(current) = self.current else { return Err(RunError::Finished) };
        let target = self.entries[current].next_id.clone();
        self.follow(Some(current), target);
        Ok(self.state)
    }

    /// Picks the choice with this original index (see [`AvailableChoice::index`]); returns the new state.
    pub fn choose(&mut self, index: usize) -> Result<RunState, RunError> {
        match self.state {
            RunState::Choice | RunState::Stuck => {}
            RunState::Line => return Err(RunError::NotAtChoice),
            RunState::Finished | RunState::StepLimit => return Err(RunError::Finished),
        }
        let Some(current) = self.current else { return Err(RunError::Finished) };
        let Some(choice) = self.entries[current].choices.get(index) else { return Err(RunError::NoSuchChoice(index)) };
        if !self.available.contains(&index) {
            return Err(RunError::ChoiceUnavailable(index));
        }
        let target = choice.next_id.clone();
        self.transcript.push(TranscriptEvent::Choice { entry_index: current, choice_index: index, text: choice.text.clone() });
        self.follow(Some(current), target);
        Ok(self.state)
    }

    /// True when no call can continue the run: it finished, is stuck or hit the step limit.
    pub fn is_finished(&self) -> bool {
        matches!(self.state, RunState::Finished | RunState::Stuck | RunState::StepLimit)
    }

    /// Current value of every variable.
    pub fn vars(&self) -> &BTreeMap<String, f64> {
        &self.vars
    }

    /// Everything shown and picked so far.
    pub fn transcript(&self) -> &[TranscriptEvent] {
        &self.transcript
    }

    /// The transcript as text: `SPEAKER: line` (the bare line without a speaker) and `> choice`.
    pub fn transcript_text(&self) -> String {
        let mut out = String::new();
        for event in &self.transcript {
            if !out.is_empty() {
                out.push('\n');
            }
            match event {
                TranscriptEvent::Line { speaker, text, .. } if speaker.is_empty() => out.push_str(text),
                TranscriptEvent::Line { speaker, text, .. } => {
                    let _ = write!(out, "{speaker}: {text}");
                }
                TranscriptEvent::Choice { text, .. } => {
                    let _ = write!(out, "> {text}");
                }
            }
        }
        out
    }

    /// Number of entries visited so far, entered or skipped.
    pub fn steps(&self) -> usize {
        self.steps
    }

    /// Things that went wrong during the run: broken links, conditions and effects that failed.
    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    fn finish(&mut self) {
        self.current = None;
        self.available.clear();
        self.state = RunState::Finished;
    }

    /// Moves to `target`, skipping entries whose condition is false, until something is on screen.
    fn follow(&mut self, from: Option<usize>, target: Option<String>) {
        let mut from = from;
        let mut target = target;
        loop {
            let Some(id) = target else {
                self.finish();
                return;
            };
            let Some(&index) = self.ids.get(&id) else {
                let source = from.and_then(|i| self.entries.get(i)).map(|e| e.id.as_str()).unwrap_or("");
                self.problems.push(format!("dialogue `{source}` links to missing entry `{id}`"));
                self.finish();
                return;
            };
            if self.steps >= self.max_steps {
                self.current = None;
                self.available.clear();
                self.state = RunState::StepLimit;
                return;
            }
            self.steps += 1;
            let entry = &self.entries[index];
            let shown = match entry.condition.as_deref() {
                None => true,
                Some(condition) => match check_condition(condition, &self.vars) {
                    Ok(holds) => holds,
                    Err(e) => {
                        self.problems.push(format!("dialogue `{}` condition `{condition}` failed: {e}", entry.id));
                        false
                    }
                },
            };
            if !shown {
                if entry.choices.is_empty() {
                    from = Some(index);
                    target = entry.next_id.clone();
                    continue;
                }
                self.finish();
                return;
            }
            for text in &entry.effects {
                if let Err(e) = parse_effect(text).and_then(|effect| effect.apply(&mut self.vars)) {
                    self.problems.push(format!("dialogue `{}` effect `{text}` failed: {e}", entry.id));
                }
            }
            self.transcript.push(TranscriptEvent::Line {
                entry_index: index,
                entry_id: entry.id.clone(),
                speaker: entry.speaker.clone(),
                text: entry.line.clone(),
            });
            self.current = Some(index);
            self.available.clear();
            if entry.choices.is_empty() {
                self.state = RunState::Line;
                return;
            }
            for (c, choice) in entry.choices.iter().enumerate() {
                let offered = match choice.condition.as_deref() {
                    None => true,
                    Some(condition) => match check_condition(condition, &self.vars) {
                        Ok(holds) => holds,
                        Err(e) => {
                            self.problems.push(format!("dialogue `{}` choice {} condition `{condition}` failed: {e}", entry.id, c + 1));
                            false
                        }
                    },
                };
                if offered {
                    self.available.push(c);
                }
            }
            self.state = if self.available.is_empty() { RunState::Stuck } else { RunState::Choice };
            return;
        }
    }
}

// ---------------------------------------------------------------------------
// Editing
// ---------------------------------------------------------------------------

/// Why an edit was refused; the document is left unchanged.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EditError {
    /// No entry has this index.
    EntryOutOfRange(usize),
    /// The entry has no choice with this index.
    ChoiceOutOfRange {
        /// Index of the entry.
        entry: usize,
        /// Index of the missing choice.
        choice: usize,
    },
    /// The id is empty or only whitespace.
    EmptyId,
    /// Another entry already has this id.
    DuplicateId(String),
    /// The id is shared with an earlier entry, so a link to it would lead elsewhere.
    AmbiguousTarget(String),
    /// The entry branches, so its `next_id` cannot be linked.
    EntryHasChoices(usize),
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EntryOutOfRange(i) => write!(f, "there is no dialogue entry {i}"),
            Self::ChoiceOutOfRange { entry, choice } => write!(f, "dialogue entry {entry} has no choice {choice}"),
            Self::EmptyId => f.write_str("a dialogue id cannot be empty"),
            Self::DuplicateId(id) => write!(f, "another dialogue entry already has id `{id}`"),
            Self::AmbiguousTarget(id) => write!(f, "id `{id}` belongs to an earlier entry too"),
            Self::EntryHasChoices(i) => write!(f, "dialogue entry {i} has choices, so it has no next link"),
        }
    }
}

impl std::error::Error for EditError {}

/// A field of an entry, with its new value, for [`set_field`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntryField {
    /// Speaker name, stored as given.
    Speaker(String),
    /// Line text, stored as given.
    Line(String),
    /// Condition; trimmed, and a blank one becomes `None`.
    Condition(Option<String>),
    /// Effects; each trimmed, blank ones dropped.
    Effects(Vec<String>),
    /// Tags; each trimmed, blank and repeated ones dropped.
    Tags(Vec<String>),
    /// Writer notes, stored as given.
    Notes(String),
}

/// A field of a choice, with its new value, for [`set_choice_field`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChoiceField {
    /// Choice text, stored as given.
    Text(String),
    /// Condition; trimmed, and a blank one becomes `None`.
    Condition(Option<String>),
}

/// What [`delete_entry`] removed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeletedEntry {
    /// The entry that was removed.
    pub entry: DialogueEntry,
    /// Number of links to it that were cleared.
    pub cleared_links: usize,
}

/// Number of a generated id (`d07` is 7).
fn generated_number(id: &str) -> Option<u64> {
    let digits = id.strip_prefix('d')?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// The id the next added entry gets: `d` and one more than the highest `d<number>` id in use.
pub fn next_entry_id(doc: &CodexDoc) -> String {
    let highest = doc.dialogues.iter().filter_map(|e| generated_number(&e.id)).max().unwrap_or(0);
    match highest.checked_add(1) {
        Some(n) => format!("d{n:02}"),
        None => {
            let used: BTreeSet<&str> = doc.dialogues.iter().map(|e| e.id.as_str()).collect();
            let mut n = 1u64;
            loop {
                let id = format!("d{n:02}");
                if !used.contains(id.as_str()) {
                    return id;
                }
                n += 1;
            }
        }
    }
}

fn check_entry(doc: &CodexDoc, index: usize) -> Result<(), EditError> {
    if index < doc.dialogues.len() { Ok(()) } else { Err(EditError::EntryOutOfRange(index)) }
}

fn check_choice(doc: &CodexDoc, index: usize, choice: usize) -> Result<(), EditError> {
    check_entry(doc, index)?;
    if choice < doc.dialogues[index].choices.len() { Ok(()) } else { Err(EditError::ChoiceOutOfRange { entry: index, choice }) }
}

fn clean_condition(condition: Option<String>) -> Option<String> {
    condition.map(|c| c.trim().to_owned()).filter(|c| !c.is_empty())
}

/// Appends a linear entry with a generated id; returns its index.
pub fn add_entry(doc: &mut CodexDoc, speaker: &str, line: &str) -> usize {
    let id = next_entry_id(doc);
    doc.dialogues.push(DialogueEntry::new(id, speaker, line));
    doc.dialogues.len() - 1
}

/// Inserts a linear entry with a generated id right after `index`; returns its index.
///
/// When `index` is linear the new entry is spliced into the chain: it takes over the old
/// `next_id` and `index` now leads to it. A branching `index` is left as it is.
pub fn add_entry_after(doc: &mut CodexDoc, index: usize, speaker: &str, line: &str) -> Result<usize, EditError> {
    check_entry(doc, index)?;
    let mut entry = DialogueEntry::new(next_entry_id(doc), speaker, line);
    let before = &mut doc.dialogues[index];
    if before.choices.is_empty() {
        entry.next_id = before.next_id.replace(entry.id.clone());
    }
    doc.dialogues.insert(index + 1, entry);
    Ok(index + 1)
}

/// Copies an entry, links included, under a generated id right after the original; returns its index.
pub fn duplicate_entry(doc: &mut CodexDoc, index: usize) -> Result<usize, EditError> {
    check_entry(doc, index)?;
    let mut copy = doc.dialogues[index].clone();
    copy.id = next_entry_id(doc);
    doc.dialogues.insert(index + 1, copy);
    Ok(index + 1)
}

/// Removes an entry and clears every `next_id` and choice target that pointed to it.
///
/// Links are left alone when another entry still carries the same id (they resolve to it).
pub fn delete_entry(doc: &mut CodexDoc, index: usize) -> Result<DeletedEntry, EditError> {
    check_entry(doc, index)?;
    let entry = doc.dialogues.remove(index);
    let mut cleared_links = 0;
    if !entry.id.trim().is_empty() && !doc.dialogues.iter().any(|e| e.id == entry.id) {
        for other in &mut doc.dialogues {
            if other.next_id.as_deref() == Some(entry.id.as_str()) {
                other.next_id = None;
                cleared_links += 1;
            }
            for choice in &mut other.choices {
                if choice.next_id.as_deref() == Some(entry.id.as_str()) {
                    choice.next_id = None;
                    cleared_links += 1;
                }
            }
        }
    }
    Ok(DeletedEntry { entry, cleared_links })
}

/// Changes the id of an entry (trimmed) and rewrites every link to it; returns how many links changed.
///
/// Links follow the entry they resolve to, so renaming a later duplicate of an id rewrites nothing.
pub fn rename_entry(doc: &mut CodexDoc, index: usize, new_id: &str) -> Result<usize, EditError> {
    check_entry(doc, index)?;
    let new_id = new_id.trim();
    if new_id.is_empty() {
        return Err(EditError::EmptyId);
    }
    if doc.dialogues.iter().enumerate().any(|(i, e)| i != index && e.id == new_id) {
        return Err(EditError::DuplicateId(new_id.to_owned()));
    }
    let old_id = doc.dialogues[index].id.clone();
    if old_id == new_id {
        return Ok(0);
    }
    let mut updated = 0;
    if find_entry(doc, &old_id) == Some(index) {
        for entry in &mut doc.dialogues {
            if entry.next_id.as_deref() == Some(old_id.as_str()) {
                entry.next_id = Some(new_id.to_owned());
                updated += 1;
            }
            for choice in &mut entry.choices {
                if choice.next_id.as_deref() == Some(old_id.as_str()) {
                    choice.next_id = Some(new_id.to_owned());
                    updated += 1;
                }
            }
        }
    }
    doc.dialogues[index].id = new_id.to_owned();
    Ok(updated)
}

/// Moves the entry at `from` so that it ends up at index `to`; returns whether the order changed.
pub fn move_entry(doc: &mut CodexDoc, from: usize, to: usize) -> Result<bool, EditError> {
    check_entry(doc, from)?;
    check_entry(doc, to)?;
    if from == to {
        return Ok(false);
    }
    let entry = doc.dialogues.remove(from);
    doc.dialogues.insert(to, entry);
    Ok(true)
}

/// Points a link of `from` to the entry `to`; returns the id it pointed to before.
///
/// `EdgeKind::Next` is refused on a branching entry, whose `next_id` would be ignored.
pub fn link(doc: &mut CodexDoc, from: usize, slot: EdgeKind, to: usize) -> Result<Option<String>, EditError> {
    check_entry(doc, from)?;
    check_entry(doc, to)?;
    let target = doc.dialogues[to].id.clone();
    if target.trim().is_empty() {
        return Err(EditError::EmptyId);
    }
    if find_entry(doc, &target) != Some(to) {
        return Err(EditError::AmbiguousTarget(target));
    }
    match slot {
        EdgeKind::Next => {
            if !doc.dialogues[from].choices.is_empty() {
                return Err(EditError::EntryHasChoices(from));
            }
            Ok(doc.dialogues[from].next_id.replace(target))
        }
        EdgeKind::Choice(choice) => {
            check_choice(doc, from, choice)?;
            Ok(doc.dialogues[from].choices[choice].next_id.replace(target))
        }
    }
}

/// Clears a link of `from`; returns the id it pointed to.
pub fn unlink(doc: &mut CodexDoc, from: usize, slot: EdgeKind) -> Result<Option<String>, EditError> {
    check_entry(doc, from)?;
    match slot {
        EdgeKind::Next => Ok(doc.dialogues[from].next_id.take()),
        EdgeKind::Choice(choice) => {
            check_choice(doc, from, choice)?;
            Ok(doc.dialogues[from].choices[choice].next_id.take())
        }
    }
}

/// Appends a choice without target to an entry; returns the index of the choice.
///
/// The first choice of a linear entry inherits its `next_id`, so the existing link survives and
/// the entry never ends up with both choices and `next_id`.
pub fn add_choice(doc: &mut CodexDoc, index: usize, text: &str) -> Result<usize, EditError> {
    check_entry(doc, index)?;
    let entry = &mut doc.dialogues[index];
    let next_id = if entry.choices.is_empty() { entry.next_id.take() } else { None };
    entry.choices.push(DialogueChoice { text: text.to_owned(), next_id, condition: None });
    Ok(entry.choices.len() - 1)
}

/// Removes a choice and returns it; an entry left without choices is linear again.
pub fn remove_choice(doc: &mut CodexDoc, index: usize, choice: usize) -> Result<DialogueChoice, EditError> {
    check_choice(doc, index, choice)?;
    Ok(doc.dialogues[index].choices.remove(choice))
}

/// Moves the choice at `from` so that it ends up at index `to`; returns whether the order changed.
pub fn move_choice(doc: &mut CodexDoc, index: usize, from: usize, to: usize) -> Result<bool, EditError> {
    check_choice(doc, index, from)?;
    check_choice(doc, index, to)?;
    if from == to {
        return Ok(false);
    }
    let choices = &mut doc.dialogues[index].choices;
    let choice = choices.remove(from);
    choices.insert(to, choice);
    Ok(true)
}

/// Sets one field of an entry; returns whether the stored value changed.
pub fn set_field(doc: &mut CodexDoc, index: usize, field: EntryField) -> Result<bool, EditError> {
    fn store<T: PartialEq>(slot: &mut T, value: T) -> bool {
        if *slot == value {
            return false;
        }
        *slot = value;
        true
    }
    check_entry(doc, index)?;
    let entry = &mut doc.dialogues[index];
    Ok(match field {
        EntryField::Speaker(value) => store(&mut entry.speaker, value),
        EntryField::Line(value) => store(&mut entry.line, value),
        EntryField::Condition(value) => store(&mut entry.condition, clean_condition(value)),
        EntryField::Effects(value) => {
            let cleaned: Vec<String> = value.iter().map(|e| e.trim().to_owned()).filter(|e| !e.is_empty()).collect();
            store(&mut entry.effects, cleaned)
        }
        EntryField::Tags(value) => {
            let mut cleaned: Vec<String> = Vec::new();
            for tag in value.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
                if !cleaned.iter().any(|t| t == tag) {
                    cleaned.push(tag.to_owned());
                }
            }
            store(&mut entry.tags, cleaned)
        }
        EntryField::Notes(value) => store(&mut entry.notes, value),
    })
}

/// Sets one field of a choice; returns whether the stored value changed.
pub fn set_choice_field(doc: &mut CodexDoc, index: usize, choice: usize, field: ChoiceField) -> Result<bool, EditError> {
    check_choice(doc, index, choice)?;
    let slot = &mut doc.dialogues[index].choices[choice];
    Ok(match field {
        ChoiceField::Text(value) => {
            let changed = slot.text != value;
            slot.text = value;
            changed
        }
        ChoiceField::Condition(value) => {
            let value = clean_condition(value);
            let changed = slot.condition != value;
            slot.condition = value;
            changed
        }
    })
}

// ---------------------------------------------------------------------------
// Script format
// ---------------------------------------------------------------------------

/// A line of a script that could not be read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptError {
    /// 1-based line number in the script text.
    pub line: usize,
    /// What is wrong with the line.
    pub message: String,
}

impl fmt::Display for ScriptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for ScriptError {}

/// Where a value is written, which decides what has to be escaped besides the common set.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    /// Ids, line text, notes, `@if` and `@do` expressions, the target of a `->` line.
    Plain,
    /// The speaker: every `:` and a reserved first character.
    Speaker,
    /// Choice text, choice target and `[if ...]` condition: `->` and `[if`.
    Inline,
    /// A tag: every `,`.
    Tag,
}

/// Escapes a value so that [`unescape`] returns it unchanged after the line was trimmed and split.
fn escape(text: &str, field: Field) -> String {
    let chars: Vec<char> = text.chars().collect();
    let last = chars.len().saturating_sub(1);
    let mut out = String::with_capacity(text.len() + 8);
    for (i, &c) in chars.iter().enumerate() {
        let edge = i == 0 || i == last;
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ' ' if edge => out.push_str("\\s"),
            _ if c.is_control() || c == '\u{2028}' || c == '\u{2029}' || (edge && c.is_whitespace()) => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            ':' if field == Field::Speaker => out.push_str("\\:"),
            ',' if field == Field::Tag => out.push_str("\\,"),
            '>' if field == Field::Inline && i > 0 && chars[i - 1] == '-' => out.push_str("\\>"),
            '[' if field == Field::Inline && chars.get(i + 1) == Some(&'i') && chars.get(i + 2) == Some(&'f') => out.push_str("\\["),
            _ => out.push(c),
        }
    }
    if field == Field::Speaker && (out.starts_with(['[', '*', '@']) || out.starts_with("->") || out.starts_with("//")) {
        out.insert(0, '\\');
    }
    out
}

/// Like [`escape`], with `\e` for an empty value so that it is still visible in the script.
fn escape_required(text: &str, field: Field) -> String {
    if text.is_empty() { "\\e".to_owned() } else { escape(text, field) }
}

/// Reverses [`escape`]; the error is the message of a [`ScriptError`].
fn unescape(raw: &str) -> Result<String, String> {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            None => return Err("a line cannot end with `\\`; write `\\\\` for a backslash".to_owned()),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('s') => out.push(' '),
            Some('e') => {}
            Some('u') => {
                if chars.next() != Some('{') {
                    return Err("expected `{` after `\\u`, as in `\\u{1F600}`".to_owned());
                }
                let mut hex = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some(h) if h.is_ascii_hexdigit() && hex.len() < 6 => hex.push(h),
                        _ => return Err("`\\u{...}` takes 1 to 6 hexadecimal digits".to_owned()),
                    }
                }
                let decoded = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32);
                match decoded {
                    Some(ch) => out.push(ch),
                    None => return Err(format!("`\\u{{{hex}}}` is not a character")),
                }
            }
            Some(p) if p.is_ascii_punctuation() => out.push(p),
            Some(other) => return Err(format!("unknown escape `\\{other}`; write `\\\\` for a backslash")),
        }
    }
    Ok(out)
}

/// Byte offset and value of every character that is not part of a backslash escape.
fn plain_chars(s: &str) -> Vec<(usize, char)> {
    let mut out = Vec::new();
    let mut iter = s.char_indices();
    while let Some((i, c)) = iter.next() {
        if c == '\\' {
            iter.next();
        } else {
            out.push((i, c));
        }
    }
    out
}

/// Byte offset of the first unescaped `:`.
fn first_colon(s: &str) -> Option<usize> {
    plain_chars(s).into_iter().find(|&(_, c)| c == ':').map(|(i, _)| i)
}

/// Byte offset of the last unescaped `->`.
fn last_arrow(s: &str) -> Option<usize> {
    let plain = plain_chars(s);
    plain.windows(2).rev().find(|w| w[0].1 == '-' && w[1] == (w[0].0 + 1, '>')).map(|w| w[0].0)
}

/// Byte offset of the `[if` that opens a trailing `[if expr]`, if the line ends with one.
fn condition_suffix(s: &str) -> Option<usize> {
    let plain = plain_chars(s);
    let &(last_at, last_char) = plain.last()?;
    if last_char != ']' || last_at + 1 != s.len() {
        return None;
    }
    let mut found = None;
    for (w, &(at, c)) in plain.iter().enumerate() {
        if c == '['
            && plain.get(w + 1) == Some(&(at + 1, 'i'))
            && plain.get(w + 2) == Some(&(at + 2, 'f'))
            && plain.get(w + 3).is_some_and(|&(next_at, next)| next_at == at + 3 && (next.is_whitespace() || next == ']'))
        {
            found = Some(at);
        }
    }
    found
}

/// Splits at every unescaped `,`.
fn split_commas(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    for (at, c) in plain_chars(s) {
        if c == ',' {
            out.push(&s[start..at]);
            start = at + 1;
        }
    }
    out.push(&s[start..]);
    out
}

/// Writes entries as a script; see the module documentation for the format.
pub fn entries_to_script(entries: &[DialogueEntry]) -> String {
    let mut out = String::new();
    for (i, entry) in entries.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let _ = writeln!(out, "[{}]", escape_required(&entry.id, Field::Plain));
        if let Some(condition) = &entry.condition {
            let _ = writeln!(out, "@if {}", escape_required(condition, Field::Plain));
        }
        if !entry.speaker.is_empty() || !entry.line.is_empty() {
            out.push_str(&escape(&entry.speaker, Field::Speaker));
            out.push(':');
            if !entry.line.is_empty() {
                out.push(' ');
                out.push_str(&escape(&entry.line, Field::Plain));
            }
            out.push('\n');
        }
        for effect in &entry.effects {
            let _ = writeln!(out, "@do {}", escape_required(effect, Field::Plain));
        }
        if !entry.tags.is_empty() {
            let tags: Vec<String> = entry.tags.iter().map(|t| escape_required(t, Field::Tag)).collect();
            let _ = writeln!(out, "@tags {}", tags.join(", "));
        }
        if !entry.notes.is_empty() {
            for piece in entry.notes.split('\n') {
                if piece.is_empty() {
                    out.push_str("//\n");
                } else {
                    let _ = writeln!(out, "// {}", escape(piece, Field::Plain));
                }
            }
        }
        for choice in &entry.choices {
            out.push('*');
            if !choice.text.is_empty() {
                out.push(' ');
                out.push_str(&escape(&choice.text, Field::Inline));
            }
            if let Some(target) = &choice.next_id {
                out.push_str(" -> ");
                out.push_str(&escape_required(target, Field::Inline));
            }
            if let Some(condition) = &choice.condition {
                out.push_str(" [if ");
                out.push_str(&escape_required(condition, Field::Inline));
                out.push(']');
            }
            out.push('\n');
        }
        if let Some(next) = &entry.next_id {
            let _ = writeln!(out, "-> {}", escape_required(next, Field::Plain));
        }
    }
    out
}

/// Writes the dialogue of a document as a script; `parse_script` reads it back unchanged.
pub fn to_script(doc: &CodexDoc) -> String {
    entries_to_script(&doc.dialogues)
}

/// An entry being read by [`parse_script`].
struct PendingEntry {
    entry: DialogueEntry,
    has_line: bool,
    notes: Vec<String>,
}

impl PendingEntry {
    fn finish(mut self) -> DialogueEntry {
        self.entry.notes = self.notes.join("\n");
        self.entry
    }
}

/// Splits a script into lines at `\n`, `\r\n` or a lone `\r`.
fn script_lines(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\n' || bytes[i] == b'\r' {
            out.push(&text[start..i]);
            if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
                i += 1;
            }
            start = i + 1;
        }
        i += 1;
    }
    out.push(&text[start..]);
    out
}

/// Cuts a trailing `[if expr]` off `rest` and returns the unescaped condition.
fn take_condition<'a>(rest: &mut &'a str) -> Result<Option<String>, String> {
    let whole: &'a str = rest;
    let Some(at) = condition_suffix(whole) else { return Ok(None) };
    let raw = whole[at + 3..whole.len() - 1].trim();
    if raw.is_empty() {
        return Err("`[if ]` needs a condition".to_owned());
    }
    let condition = unescape(raw)?;
    *rest = whole[..at].trim_end();
    Ok(Some(condition))
}

/// Reads one choice line, without its leading `*`.
fn parse_choice(body: &str) -> Result<DialogueChoice, String> {
    let mut rest = body.trim();
    let mut condition = take_condition(&mut rest)?;
    let mut next_id = None;
    if let Some(at) = last_arrow(rest) {
        let raw = rest[at + 2..].trim();
        if raw.is_empty() {
            return Err("`->` needs the id of an entry".to_owned());
        }
        next_id = Some(unescape(raw)?);
        rest = rest[..at].trim_end();
        // Writers also put the condition before the arrow: `* text [if expr] -> id`.
        if condition.is_none() {
            condition = take_condition(&mut rest)?;
        }
    }
    Ok(DialogueChoice { text: unescape(rest)?, next_id, condition })
}

/// Reads a script back into entries; on failure every faulty line is reported.
///
/// See the module documentation for the format. Ids are not checked for duplicates and links are
/// not resolved here: run [`validate_graph`] on the resulting document for that.
pub fn parse_script(text: &str) -> Result<Vec<DialogueEntry>, Vec<ScriptError>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut entries: Vec<DialogueEntry> = Vec::new();
    let mut errors: Vec<ScriptError> = Vec::new();
    let mut pending: Option<PendingEntry> = None;
    let mut orphan_reported = false;

    for (n, raw_line) in script_lines(text).into_iter().enumerate() {
        let number = n + 1;
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let mut fail = |message: String| errors.push(ScriptError { line: number, message });

        if line.starts_with('[') {
            if let Some(done) = pending.take() {
                entries.push(done.finish());
            }
            // A new block starts even when its id is faulty, so the lines below report their own errors only.
            let mut entry = DialogueEntry::default();
            let closed = plain_chars(line).last().is_some_and(|&(at, c)| c == ']' && at + 1 == line.len() && at > 0);
            if !closed {
                fail("an id line must end with `]`; to start a spoken line with `[`, write `\\[`".to_owned());
            } else {
                let raw = line[1..line.len() - 1].trim();
                if raw.is_empty() {
                    fail("empty id; write `[\\e]` if the id really is empty".to_owned());
                } else {
                    match unescape(raw) {
                        Ok(id) => entry.id = id,
                        Err(message) => fail(message),
                    }
                }
            }
            pending = Some(PendingEntry { entry, has_line: false, notes: Vec::new() });
            continue;
        }

        let Some(current) = pending.as_mut() else {
            if !line.starts_with("//") && !orphan_reported {
                orphan_reported = true;
                fail("expected an `[id]` line before the first entry".to_owned());
            }
            continue;
        };

        if let Some(body) = line.strip_prefix("//") {
            match unescape(body.trim()) {
                Ok(note) => current.notes.push(note),
                Err(message) => fail(message),
            }
        } else if line.starts_with('@') {
            let (keyword, body) = match line.find(char::is_whitespace) {
                Some(at) => (&line[..at], line[at..].trim()),
                None => (line, ""),
            };
            match keyword {
                "@if" => {
                    if current.entry.condition.is_some() {
                        fail("this entry already has an `@if` condition".to_owned());
                    } else if body.is_empty() {
                        fail("`@if` needs a condition".to_owned());
                    } else {
                        match unescape(body) {
                            Ok(condition) => current.entry.condition = Some(condition),
                            Err(message) => fail(message),
                        }
                    }
                }
                "@do" => {
                    if body.is_empty() {
                        fail("`@do` needs an effect such as `gold += 10`".to_owned());
                    } else {
                        match unescape(body) {
                            Ok(effect) => current.entry.effects.push(effect),
                            Err(message) => fail(message),
                        }
                    }
                }
                "@tags" => {
                    for raw in split_commas(body).into_iter().map(str::trim).filter(|t| !t.is_empty()) {
                        match unescape(raw) {
                            Ok(tag) => current.entry.tags.push(tag),
                            Err(message) => fail(message),
                        }
                    }
                }
                other => fail(format!("unknown directive `{other}`; use `@if`, `@do` or `@tags`, or write `\\@` for a speaker that starts with `@`")),
            }
        } else if let Some(body) = line.strip_prefix('*') {
            match parse_choice(body) {
                Ok(choice) => current.entry.choices.push(choice),
                Err(message) => fail(message),
            }
        } else if let Some(body) = line.strip_prefix("->") {
            let raw = body.trim();
            if current.entry.next_id.is_some() {
                fail("this entry already has a `->` line".to_owned());
            } else if raw.is_empty() {
                fail("`->` needs the id of an entry".to_owned());
            } else {
                match unescape(raw) {
                    Ok(next) => current.entry.next_id = Some(next),
                    Err(message) => fail(message),
                }
            }
        } else if current.has_line {
            fail("this entry already has a line; start a new entry with `[id]`".to_owned());
        } else {
            let (speaker_raw, text_raw) = match first_colon(line) {
                Some(at) => (line[..at].trim(), line[at + 1..].trim()),
                None => ("", line),
            };
            match (unescape(speaker_raw), unescape(text_raw)) {
                (Ok(speaker), Ok(text)) => {
                    current.entry.speaker = speaker;
                    current.entry.line = text;
                    current.has_line = true;
                }
                (Err(message), _) | (_, Err(message)) => fail(message),
            }
        }
    }
    if let Some(done) = pending.take() {
        entries.push(done.finish());
    }
    if errors.is_empty() { Ok(entries) } else { Err(errors) }
}

// ---------------------------------------------------------------------------
// Exports
// ---------------------------------------------------------------------------

/// Column names of the localisation table, in order.
pub const LOCALISATION_COLUMNS: [&str; 5] = ["key", "id", "speaker", "kind", "text"];

/// Name of the table [`write_localisation_table`] creates or replaces.
pub const LOCALISATION_TABLE: &str = "localisation";

/// One translatable string: the line of an entry or the text of one of its choices.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalisationRow {
    /// Stable key: `<id>.line` or `<id>.choice.<index>` (index from 0).
    pub key: String,
    /// Id of the entry.
    pub entry_id: String,
    /// Speaker of the entry, for the translator's context.
    pub speaker: String,
    /// Index of the choice, `None` for the line itself.
    pub choice_index: Option<usize>,
    /// The text to translate.
    pub text: String,
}

impl LocalisationRow {
    /// The cells of the row in [`LOCALISATION_COLUMNS`] order; `kind` is `line` or `choice`.
    pub fn cells(&self) -> [String; 5] {
        let kind = if self.choice_index.is_some() { "choice" } else { "line" };
        [self.key.clone(), self.entry_id.clone(), self.speaker.clone(), kind.to_owned(), self.text.clone()]
    }

    /// The row as a `CodexTable` row: column name to string value.
    pub fn to_record(&self) -> BTreeMap<String, Value> {
        LOCALISATION_COLUMNS.iter().zip(self.cells()).map(|(column, cell)| ((*column).to_owned(), Value::String(cell))).collect()
    }
}

/// Every translatable string, in document order: each entry's line followed by its choices.
pub fn localisation_rows(doc: &CodexDoc) -> Vec<LocalisationRow> {
    let mut rows = Vec::new();
    for entry in &doc.dialogues {
        rows.push(LocalisationRow {
            key: format!("{}.line", entry.id),
            entry_id: entry.id.clone(),
            speaker: entry.speaker.clone(),
            choice_index: None,
            text: entry.line.clone(),
        });
        for (c, choice) in entry.choices.iter().enumerate() {
            rows.push(LocalisationRow {
                key: format!("{}.choice.{c}", entry.id),
                entry_id: entry.id.clone(),
                speaker: entry.speaker.clone(),
                choice_index: Some(c),
                text: choice.text.clone(),
            });
        }
    }
    rows
}

/// The localisation table as RFC 4180 CSV with a header row.
pub fn localisation_csv(doc: &CodexDoc) -> String {
    fn field(text: &str) -> String {
        if text.contains([',', '"', '\n', '\r']) { format!("\"{}\"", text.replace('"', "\"\"")) } else { text.to_owned() }
    }
    let mut out = LOCALISATION_COLUMNS.join(",");
    out.push('\n');
    for row in localisation_rows(doc) {
        out.push_str(&row.cells().iter().map(|cell| field(cell)).collect::<Vec<_>>().join(","));
        out.push('\n');
    }
    out
}

/// Creates or refreshes the table named [`LOCALISATION_TABLE`] inside the document; returns its index in `doc.tables`.
///
/// Every cell is a string, so the spreadsheet engine (`CodexTable::to_csv`) exports it as it is.
/// An existing table of that name keeps its position; its columns and rows are replaced.
pub fn write_localisation_table(doc: &mut CodexDoc) -> usize {
    let columns: Vec<String> = LOCALISATION_COLUMNS.iter().map(|c| (*c).to_owned()).collect();
    let rows: Vec<BTreeMap<String, Value>> = localisation_rows(doc).iter().map(LocalisationRow::to_record).collect();
    let index = match doc.tables.iter().position(|t| t.name == LOCALISATION_TABLE) {
        Some(index) => index,
        None => {
            // Built through `add_table` so that fields other modules add to the table keep their defaults.
            doc.add_table(LOCALISATION_TABLE, columns.clone());
            doc.tables.len().saturating_sub(1)
        }
    };
    if let Some(table) = doc.tables.get_mut(index) {
        table.columns = columns;
        table.rows = rows;
    }
    index
}

/// Line and word count of one speaker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeakerStats {
    /// Speaker name; empty for narration.
    pub speaker: String,
    /// Number of entries spoken.
    pub lines: usize,
    /// Number of words in those entries' lines.
    pub words: usize,
}

/// Size of a dialogue.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialogueStats {
    /// Number of entries.
    pub entries: usize,
    /// Number of entries that offer choices.
    pub branching_entries: usize,
    /// Number of choices over all entries.
    pub choices: usize,
    /// Words in entry lines (whitespace-separated).
    pub words: usize,
    /// Words in choice texts.
    pub choice_words: usize,
    /// Per speaker, most lines first and then by name.
    pub speakers: Vec<SpeakerStats>,
}

/// Counts entries, choices and words, in total and per speaker.
pub fn statistics(doc: &CodexDoc) -> DialogueStats {
    let mut stats = DialogueStats { entries: doc.dialogues.len(), ..DialogueStats::default() };
    let mut speakers: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for entry in &doc.dialogues {
        let words = entry.line.split_whitespace().count();
        stats.words += words;
        if !entry.choices.is_empty() {
            stats.branching_entries += 1;
        }
        stats.choices += entry.choices.len();
        stats.choice_words += entry.choices.iter().map(|c| c.text.split_whitespace().count()).sum::<usize>();
        let slot = speakers.entry(entry.speaker.as_str()).or_default();
        slot.0 += 1;
        slot.1 += words;
    }
    stats.speakers = speakers.into_iter().map(|(speaker, (lines, words))| SpeakerStats { speaker: speaker.to_owned(), lines, words }).collect();
    stats.speakers.sort_by(|a, b| b.lines.cmp(&a.lines).then_with(|| a.speaker.cmp(&b.speaker)));
    stats
}

/// The dialogue entries as engine JSON: the `dialogues` array of `compile_codex`.
///
/// Every entry carries `id`, `speaker`, `line`, `next_id`, `choices` (`text`, `next_id`,
/// `condition`), `condition`, `effects` (as written), `effect_ops` (the effects that parse, split
/// into `name`, `op`, `expr`) and `tags`. Writer notes are left out.
pub fn compile_dialogues(doc: &CodexDoc) -> Value {
    let entries: Vec<Value> = doc
        .dialogues
        .iter()
        .map(|entry| {
            let choices: Vec<Value> = entry.choices.iter().map(|c| json!({ "text": c.text, "next_id": c.next_id, "condition": c.condition })).collect();
            let effect_ops: Vec<Value> = entry
                .effects
                .iter()
                .filter_map(|text| parse_effect(text).ok())
                .map(|effect| json!({ "name": effect.name, "op": effect.op.symbol(), "expr": effect.expr }))
                .collect();
            json!({
                "id": entry.id,
                "speaker": entry.speaker,
                "line": entry.line,
                "next_id": entry.next_id,
                "choices": choices,
                "condition": entry.condition,
                "effects": entry.effects,
                "effect_ops": effect_ops,
                "tags": entry.tags,
            })
        })
        .collect();
    Value::Array(entries)
}

/// The variables of the dialogue as engine JSON: the `dialogue_variables` object of `compile_codex`.
///
/// `reads` and `writes` are sorted name lists (see [`variables_read`] and [`variables_written`]);
/// the engine can declare every name with the value 0 before a conversation starts.
pub fn compile_variables(doc: &CodexDoc) -> Value {
    json!({ "reads": variables_read(doc), "writes": variables_written(doc) })
}
