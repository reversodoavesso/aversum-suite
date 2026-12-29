//! Tests of `creative::dialogue`, the narrative engine of Tablen Codex.

use std::collections::{BTreeMap, BTreeSet};

use creative::dialogue::{
    self as dlg, AvailableChoice, ChoiceField, DeletedEntry, DialogueChoice, DialogueEdge, DialogueEntry,
    DialogueGraph, DialogueRunner, DialogueStats, EdgeKind, EditError, Effect, EffectOp, EntryField, IssueCode,
    LocalisationRow, NodeLayout, RunError, RunState, ScriptError, Severity, SpeakerStats, TranscriptEvent,
    VariableUse,
};
use creative::{CodexDoc, Vec2, compile_codex, validate_dialogues};
use serde_json::json;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn entry(id: &str, speaker: &str, line: &str) -> DialogueEntry {
    DialogueEntry::new(id, speaker, line)
}

fn linear(id: &str, next: Option<&str>) -> DialogueEntry {
    DialogueEntry { next_id: next.map(str::to_owned), ..DialogueEntry::new(id, "NPC", format!("line of {id}")) }
}

fn choice(text: &str, next: Option<&str>, condition: Option<&str>) -> DialogueChoice {
    DialogueChoice { text: text.to_owned(), next_id: next.map(str::to_owned), condition: condition.map(str::to_owned) }
}

fn doc_of(entries: Vec<DialogueEntry>) -> CodexDoc {
    let mut doc = CodexDoc::new("Test");
    doc.dialogues = entries;
    doc
}

fn vars(pairs: &[(&str, f64)]) -> BTreeMap<String, f64> {
    pairs.iter().map(|(name, value)| ((*name).to_owned(), *value)).collect()
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

/// Small deterministic generator for the invariant loops.
struct XorShift(u64);

impl XorShift {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    fn chance(&mut self, one_in: usize) -> bool {
        self.below(one_in) == 0
    }
}

/// start -> left/right/merge, left -> merge, right -> merge, merge -> end, end -> start/bye,
/// plus a two-entry loop nothing leads to.
fn graph_doc() -> CodexDoc {
    doc_of(vec![
        DialogueEntry {
            choices: vec![choice("Left", Some("left"), None), choice("Right", Some("right"), None), choice("Skip", Some("merge"), None)],
            ..entry("start", "GUIDE", "Which way?")
        },
        linear("left", Some("merge")),
        linear("right", Some("merge")),
        linear("merge", Some("end")),
        DialogueEntry { choices: vec![choice("Again", Some("start"), None), choice("Bye", Some("bye"), None)], ..entry("end", "GUIDE", "Done?") },
        linear("bye", None),
        linear("loop_a", Some("loop_b")),
        linear("loop_b", Some("loop_a")),
    ])
}

// ---------------------------------------------------------------------------
// Model
// ---------------------------------------------------------------------------

#[test]
fn old_files_load_and_plain_entries_serialize_as_before() {
    let old = r#"{"title":"Lore","tables":[],"dialogues":[
        {"id":"d1","speaker":"NPC","line":"Hello","next_id":"d2"},
        {"id":"d2","speaker":"NPC","line":"Bye","next_id":null},
        {"id":"d3","speaker":"NPC","line":"No link key"}]}"#;
    let doc: CodexDoc = serde_json::from_str(old).unwrap();
    assert_eq!(
        doc.dialogues[0],
        DialogueEntry {
            id: "d1".into(),
            speaker: "NPC".into(),
            line: "Hello".into(),
            next_id: Some("d2".into()),
            choices: Vec::new(),
            condition: None,
            effects: Vec::new(),
            tags: Vec::new(),
            notes: String::new(),
        }
    );
    assert_eq!(doc.dialogues[1], entry("d2", "NPC", "Bye"));
    assert_eq!(doc.dialogues[2], entry("d3", "NPC", "No link key"));

    // An entry that uses none of the new fields is written exactly as the old model wrote it.
    assert_eq!(serde_json::to_value(&doc.dialogues[0]).unwrap(), json!({ "id": "d1", "speaker": "NPC", "line": "Hello", "next_id": "d2" }));
    assert_eq!(serde_json::to_value(&doc.dialogues[1]).unwrap(), json!({ "id": "d2", "speaker": "NPC", "line": "Bye", "next_id": null }));
}

#[test]
fn new_fields_round_trip_through_json() {
    let text = r#"{"id":"d3","speaker":"CAPTAIN","line":"Well?",
        "choices":[{"text":"Yes"},{"text":"No","next_id":"d4","condition":"gold > 1"}],
        "condition":"met == 0","effects":["met = 1","gold += 10"],"tags":["start"],"notes":"keep short"}"#;
    let parsed: DialogueEntry = serde_json::from_str(text).unwrap();
    let expected = DialogueEntry {
        id: "d3".into(),
        speaker: "CAPTAIN".into(),
        line: "Well?".into(),
        next_id: None,
        choices: vec![choice("Yes", None, None), choice("No", Some("d4"), Some("gold > 1"))],
        condition: Some("met == 0".into()),
        effects: strings(&["met = 1", "gold += 10"]),
        tags: strings(&["start"]),
        notes: "keep short".into(),
    };
    assert_eq!(parsed, expected);
    assert!(parsed.is_branching());
    assert!(!entry("x", "", "").is_branching());

    let mut doc = CodexDoc::new("Story");
    doc.add_dialogue("d1", "NPC", "Hello", Some("d3".into()));
    doc.dialogues.push(expected);
    assert_eq!(doc.dialogues[0], DialogueEntry { next_id: Some("d3".into()), ..entry("d1", "NPC", "Hello") });
    let back: CodexDoc = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
    assert_eq!(back, doc);
}

// ---------------------------------------------------------------------------
// Conditions and effects
// ---------------------------------------------------------------------------

#[test]
fn conditions_treat_unknown_variables_as_zero() {
    assert_eq!(dlg::check_condition("gold >= 10", &vars(&[("gold", 10.0)])), Ok(true));
    assert_eq!(dlg::check_condition("gold >= 10", &vars(&[("gold", 9.5)])), Ok(false));
    assert_eq!(dlg::check_condition("gold >= 10", &BTreeMap::new()), Ok(false));
    assert_eq!(dlg::check_condition("met_captain == 0", &BTreeMap::new()), Ok(true));
    assert_eq!(dlg::check_condition("met_captain", &vars(&[("met_captain", -3.0)])), Ok(true));
    assert_eq!(dlg::check_condition("IF(has_key, 0, 5)", &BTreeMap::new()), Ok(true));
    assert_eq!(dlg::check_condition("IF(has_key, 0, 5)", &vars(&[("has_key", 1.0)])), Ok(false));
    assert_eq!(dlg::check_condition("(gold >= 10) * (rank > 2)", &vars(&[("gold", 12.0), ("rank", 2.0)])), Ok(false));
    assert_eq!(dlg::check_condition("(gold >= 10) * (rank > 2)", &vars(&[("gold", 12.0), ("rank", 3.0)])), Ok(true));
    // A blank condition always holds; a malformed one is an error, not false.
    assert_eq!(dlg::check_condition("", &BTreeMap::new()), Ok(true));
    assert_eq!(dlg::check_condition("   ", &BTreeMap::new()), Ok(true));
    assert!(dlg::check_condition("gold >", &BTreeMap::new()).is_err());
    assert!(dlg::check_condition("gold $ 3", &BTreeMap::new()).is_err());
    assert!(dlg::check_condition("1 / missing", &BTreeMap::new()).is_err());

    // The caller's map is never touched by the zero defaults.
    let scope = vars(&[("b", 3.0)]);
    assert_eq!(dlg::eval_expression("a + b * 2", &scope), Ok(6.0));
    assert_eq!(scope, vars(&[("b", 3.0)]));
}

#[test]
fn expression_variables_skip_functions_and_repeats() {
    assert_eq!(dlg::expression_variables("IF(gold >= price * 2, rank, MAX (gold, 1)) + gold"), strings(&["gold", "price", "rank"]));
    assert_eq!(dlg::expression_variables("2.5 * 10"), Vec::<String>::new());
    assert_eq!(dlg::expression_variables(""), Vec::<String>::new());
    assert_eq!(dlg::expression_variables("_a1 + b_2 - _a1"), strings(&["_a1", "b_2"]));
}

#[test]
fn validate_expression_separates_syntax_from_values() {
    assert_eq!(dlg::validate_expression("gold >= 10"), Ok(()));
    // Fails for x = 0 only: the expression itself is fine.
    assert_eq!(dlg::validate_expression("1 / x"), Ok(()));
    assert_eq!(dlg::validate_expression("1 / (x - 1) / x"), Ok(()));
    assert!(dlg::validate_expression("").is_err());
    assert!(dlg::validate_expression("a +").is_err());
    assert!(dlg::validate_expression("(a + 1").is_err());
    assert!(dlg::validate_expression("a b").is_err());
    assert!(dlg::validate_expression("1 / 0").is_err());
    assert!(dlg::validate_expression("NO_SUCH_FUNCTION(1)").is_err());
}

#[test]
fn oversized_expressions_are_refused_without_recursing() {
    let parens = format!("{}1{}", "(".repeat(200_000), ")".repeat(200_000));
    let minuses = format!("{}1", "-".repeat(200_000));
    let powers = format!("2{}", "^2".repeat(500));
    let long = format!("1{}", " + 1".repeat(1000));
    for expr in [&parens, &minuses, &powers, &long] {
        assert!(dlg::check_condition(expr, &BTreeMap::new()).is_err());
        assert!(dlg::validate_expression(expr).is_err());
        assert!(dlg::parse_effect(&format!("x = {expr}")).is_err());
    }
    // Just inside the limits.
    let nested = format!("{}1{}", "(".repeat(dlg::MAX_EXPRESSION_NESTING), ")".repeat(dlg::MAX_EXPRESSION_NESTING));
    assert_eq!(dlg::eval_expression(&nested, &BTreeMap::new()), Ok(1.0));
    let too_nested = format!("{}1{}", "(".repeat(dlg::MAX_EXPRESSION_NESTING + 1), ")".repeat(dlg::MAX_EXPRESSION_NESTING + 1));
    assert!(dlg::eval_expression(&too_nested, &BTreeMap::new()).is_err());

    let doc = doc_of(vec![DialogueEntry { condition: Some(parens), effects: vec![format!("x = {minuses}")], ..entry("a", "A", "hi") }]);
    let codes: Vec<IssueCode> = dlg::validate_graph(&doc).iter().map(|i| i.code).collect();
    assert_eq!(codes, vec![IssueCode::BadCondition, IssueCode::BadEffect]);
    // A condition that cannot be evaluated counts as false: the entry is skipped and the run reports it.
    let runner = DialogueRunner::start(&doc, "a", BTreeMap::new()).unwrap();
    assert_eq!(runner.state(), RunState::Finished);
    assert_eq!(runner.transcript(), &[] as &[TranscriptEvent]);
    assert_eq!(runner.problems().len(), 1);
}

#[test]
fn effects_parse_and_apply() {
    assert_eq!(dlg::parse_effect("gold += 10"), Ok(Effect { name: "gold".into(), op: EffectOp::Add, expr: "10".into() }));
    assert_eq!(dlg::parse_effect("  hp=MAX(hp - dmg, 0)  "), Ok(Effect { name: "hp".into(), op: EffectOp::Set, expr: "MAX(hp - dmg, 0)".into() }));
    assert_eq!(dlg::parse_effect("met_captain = 1"), Ok(Effect { name: "met_captain".into(), op: EffectOp::Set, expr: "1".into() }));
    assert_eq!(dlg::parse_effect("x -= y"), Ok(Effect { name: "x".into(), op: EffectOp::Sub, expr: "y".into() }));
    assert_eq!(dlg::parse_effect("x*=2"), Ok(Effect { name: "x".into(), op: EffectOp::Mul, expr: "2".into() }));
    assert_eq!(dlg::parse_effect("x /= 4"), Ok(Effect { name: "x".into(), op: EffectOp::Div, expr: "4".into() }));
    // A comparison on the right-hand side is still an assignment.
    assert_eq!(dlg::parse_effect("rich = gold >= 100"), Ok(Effect { name: "rich".into(), op: EffectOp::Set, expr: "gold >= 100".into() }));
    assert_eq!(dlg::parse_effect("gold+=10").unwrap().to_string(), "gold += 10");
    assert_eq!([EffectOp::Set, EffectOp::Add, EffectOp::Sub, EffectOp::Mul, EffectOp::Div].map(EffectOp::symbol), ["=", "+=", "-=", "*=", "/="]);

    for bad in ["", "   ", "gold", "gold == 3", "3x = 1", "gold += ", "gold = (1 + ", "= 5", "gold ++ 1", "gold + = 1", "my gold = 1", "ouro\u{e9} = 1"] {
        assert!(dlg::parse_effect(bad).is_err(), "`{bad}` should not parse");
    }

    let mut scope = BTreeMap::new();
    let apply = |text: &str, scope: &mut BTreeMap<String, f64>| dlg::parse_effect(text).unwrap().apply(scope);
    assert_eq!(apply("gold = 5", &mut scope), Ok(5.0));
    assert_eq!(apply("gold += 10", &mut scope), Ok(15.0));
    assert_eq!(apply("gold -= 3", &mut scope), Ok(12.0));
    assert_eq!(apply("gold *= 2", &mut scope), Ok(24.0));
    assert_eq!(apply("gold /= 4", &mut scope), Ok(6.0));
    assert!(apply("gold /= 0", &mut scope).is_err());
    assert!(apply("gold /= unset", &mut scope).is_err());
    assert_eq!(scope, vars(&[("gold", 6.0)]));
    // Unknown variables count as 0 on both sides.
    assert_eq!(apply("bonus += gold * 2", &mut scope), Ok(12.0));
    assert_eq!(apply("x = y", &mut scope), Ok(0.0));
    assert_eq!(apply("gold = gold * gold - 1", &mut scope), Ok(35.0));
    assert_eq!(scope, vars(&[("bonus", 12.0), ("gold", 35.0), ("x", 0.0)]));

    assert_eq!(dlg::parse_effect("gold += bonus").unwrap().reads(), strings(&["bonus", "gold"]));
    assert_eq!(dlg::parse_effect("gold = bonus").unwrap().reads(), strings(&["bonus"]));
    assert_eq!(dlg::parse_effect("gold *= gold").unwrap().reads(), strings(&["gold"]));
}

#[test]
fn variables_list_readers_and_writers() {
    let doc = doc_of(vec![
        DialogueEntry { effects: strings(&["met_captain = 1", "gold += 10"]), ..entry("a", "A", "hi") },
        DialogueEntry {
            condition: Some("met_captain == 0".into()),
            choices: vec![choice("Pay", None, Some("gold >= price")), choice("Leave", None, None)],
            effects: strings(&["this is not an effect", "debt = price - gold"]),
            ..entry("b", "B", "toll")
        },
        DialogueEntry { condition: Some("gold > 0".into()), effects: strings(&["gold = 0"]), ..entry("c", "C", "robbed") },
    ]);
    assert_eq!(
        dlg::variables(&doc),
        vec![
            VariableUse { name: "debt".into(), read_by: vec![], written_by: vec![1] },
            VariableUse { name: "gold".into(), read_by: vec![0, 1, 2], written_by: vec![0, 2] },
            VariableUse { name: "met_captain".into(), read_by: vec![1], written_by: vec![0] },
            VariableUse { name: "price".into(), read_by: vec![1], written_by: vec![] },
        ]
    );
    assert_eq!(dlg::variables_read(&doc), strings(&["gold", "met_captain", "price"]));
    assert_eq!(dlg::variables_written(&doc), strings(&["debt", "gold", "met_captain"]));
    assert_eq!(dlg::variables(&CodexDoc::new("empty")), Vec::new());
}

// ---------------------------------------------------------------------------
// Graph analysis
// ---------------------------------------------------------------------------

#[test]
fn graph_queries_on_a_graph_with_cycles() {
    let doc = graph_doc();
    let graph = DialogueGraph::build(&doc);
    assert_eq!(graph.len(), 8);
    assert!(!graph.is_empty());
    assert_eq!(graph.index_of("merge"), Some(3));
    assert_eq!(graph.index_of("nope"), None);
    assert_eq!(dlg::find_entry(&doc, "loop_b"), Some(7));
    assert_eq!(dlg::find_entry(&doc, ""), None);

    assert_eq!(graph.successors(0), &[1, 2, 3]);
    assert_eq!(graph.successors(3), &[4]);
    assert_eq!(graph.successors(4), &[0, 5]);
    assert_eq!(graph.successors(5), &[] as &[usize]);
    assert_eq!(graph.successors(99), &[] as &[usize]);
    assert_eq!(graph.predecessors(0), &[4]);
    assert_eq!(graph.predecessors(3), &[0, 1, 2]);
    assert_eq!(graph.predecessors(6), &[7]);
    assert_eq!(graph.predecessors(99), &[] as &[usize]);

    // `start` has an incoming link, so nothing is a root; the first entry is the entry point.
    assert_eq!(graph.roots(), Vec::<usize>::new());
    assert_eq!(graph.entry_points(), vec![0]);
    assert_eq!(graph.reachable_from(0), vec![0, 1, 2, 3, 4, 5]);
    assert_eq!(graph.reachable_from(3), vec![0, 1, 2, 3, 4, 5]);
    assert_eq!(graph.reachable_from(5), vec![5]);
    assert_eq!(graph.reachable_from(6), vec![6, 7]);
    assert_eq!(graph.reachable_from(8), Vec::<usize>::new());
    assert_eq!(graph.unreachable(), vec![6, 7]);
    assert_eq!(graph.dead_ends(), vec![5]);
    assert_eq!(graph.cycles(), vec![vec![0, 1, 2, 3, 4], vec![6, 7]]);

    let expected_edges = vec![
        DialogueEdge { from: 0, to: 1, kind: EdgeKind::Choice(0) },
        DialogueEdge { from: 0, to: 2, kind: EdgeKind::Choice(1) },
        DialogueEdge { from: 0, to: 3, kind: EdgeKind::Choice(2) },
        DialogueEdge { from: 1, to: 3, kind: EdgeKind::Next },
        DialogueEdge { from: 2, to: 3, kind: EdgeKind::Next },
        DialogueEdge { from: 3, to: 4, kind: EdgeKind::Next },
        DialogueEdge { from: 4, to: 0, kind: EdgeKind::Choice(0) },
        DialogueEdge { from: 4, to: 5, kind: EdgeKind::Choice(1) },
        DialogueEdge { from: 6, to: 7, kind: EdgeKind::Next },
        DialogueEdge { from: 7, to: 6, kind: EdgeKind::Next },
    ];
    assert_eq!(graph.edges(), expected_edges.as_slice());
    assert_eq!(dlg::edges(&doc), expected_edges);
}

#[test]
fn graph_entry_points_roots_and_link_resolution() {
    // Two conversations and a loop island; a self link does not stop an entry from being a root.
    let mut doc = doc_of(vec![
        linear("a", Some("b")),
        linear("b", None),
        linear("solo", Some("solo")),
        linear("x", Some("y")),
        linear("y", Some("x")),
        linear("other", Some("b")),
    ]);
    let graph = DialogueGraph::build(&doc);
    assert_eq!(graph.roots(), vec![0, 2, 5]);
    assert_eq!(graph.entry_points(), vec![0, 2, 5]);
    assert_eq!(graph.unreachable(), vec![3, 4]);
    assert_eq!(graph.cycles(), vec![vec![2], vec![3, 4]]);
    assert_eq!(graph.dead_ends(), vec![1]);
    assert_eq!(graph.predecessors(1), &[0, 5]);

    // The `start` tag turns an entry into an entry point.
    doc.dialogues[4].tags = strings(&["boss", dlg::START_TAG]);
    let graph = DialogueGraph::build(&doc);
    assert_eq!(graph.roots(), vec![0, 2, 5]);
    assert_eq!(graph.entry_points(), vec![0, 2, 4, 5]);
    assert_eq!(graph.unreachable(), Vec::<usize>::new());

    // Links resolve to the first entry with the id, broken links give no edge, a branching entry
    // ignores its `next_id`, repeated targets give one successor but one edge per choice.
    let doc = doc_of(vec![
        DialogueEntry {
            next_id: Some("c".into()),
            choices: vec![choice("one", Some("b"), None), choice("two", Some("b"), None), choice("three", Some("ghost"), None), choice("four", None, None)],
            ..entry("a", "A", "hi")
        },
        linear("b", Some("")),
        linear("c", None),
        linear("b", Some("a")),
        linear("", Some("c")),
    ]);
    let graph = DialogueGraph::build(&doc);
    assert_eq!(graph.edges(), &[
        DialogueEdge { from: 0, to: 1, kind: EdgeKind::Choice(0) },
        DialogueEdge { from: 0, to: 1, kind: EdgeKind::Choice(1) },
        DialogueEdge { from: 3, to: 0, kind: EdgeKind::Next },
        DialogueEdge { from: 4, to: 2, kind: EdgeKind::Next },
    ]);
    assert_eq!(graph.successors(0), &[1]);
    assert_eq!(graph.predecessors(1), &[0]);
    assert_eq!(graph.index_of("b"), Some(1));
    assert_eq!(graph.index_of(""), None);
    assert_eq!(graph.roots(), vec![3, 4]);
    assert_eq!(graph.dead_ends(), vec![1, 2]);

    let empty = DialogueGraph::build(&CodexDoc::new("empty"));
    assert!(empty.is_empty());
    assert_eq!(empty.roots(), Vec::<usize>::new());
    assert_eq!(empty.unreachable(), Vec::<usize>::new());
    assert_eq!(empty.cycles(), Vec::<Vec<usize>>::new());
    assert_eq!(empty.layout(), Vec::<NodeLayout>::new());
}

/// Reference reachability: plain fixed-point iteration over the edge list.
fn reference_reach(n: usize, edges: &[DialogueEdge], start: usize) -> Vec<usize> {
    let mut mask = vec![false; n];
    mask[start] = true;
    loop {
        let mut changed = false;
        for e in edges {
            if mask[e.from] && !mask[e.to] {
                mask[e.to] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    (0..n).filter(|&i| mask[i]).collect()
}

fn random_doc(rng: &mut XorShift, n: usize) -> CodexDoc {
    let mut entries = Vec::new();
    for i in 0..n {
        let mut e = entry(&format!("n{i}"), "S", "text");
        let target = |rng: &mut XorShift| if rng.chance(6) { "missing".to_owned() } else { format!("n{}", rng.below(n)) };
        if rng.chance(3) {
            for c in 0..1 + rng.below(3) {
                let next = if rng.chance(4) { None } else { Some(target(rng)) };
                e.choices.push(DialogueChoice { text: format!("c{c}"), next_id: next, condition: None });
            }
        }
        if rng.chance(2) {
            e.next_id = Some(target(rng));
        }
        if rng.chance(12) {
            e.tags.push(dlg::START_TAG.to_owned());
        }
        entries.push(e);
    }
    doc_of(entries)
}

#[test]
fn graph_invariants_hold_on_random_graphs() {
    let mut rng = XorShift(0x9E37_79B9_7F4A_7C15);
    for round in 0..300 {
        let n = 1 + rng.below(14);
        let doc = random_doc(&mut rng, n);
        let graph = DialogueGraph::build(&doc);
        let edges = graph.edges().to_vec();

        for i in 0..n {
            // Successors and predecessors mirror the edge list.
            let succ: BTreeSet<usize> = edges.iter().filter(|e| e.from == i).map(|e| e.to).collect();
            let pred: BTreeSet<usize> = edges.iter().filter(|e| e.to == i).map(|e| e.from).collect();
            assert_eq!(graph.successors(i).iter().copied().collect::<BTreeSet<_>>(), succ, "round {round}");
            assert_eq!(graph.successors(i).len(), succ.len(), "round {round}: successors repeat");
            assert_eq!(graph.predecessors(i).iter().copied().collect::<BTreeSet<_>>(), pred, "round {round}");
            assert_eq!(graph.reachable_from(i), reference_reach(n, &edges, i), "round {round}");
        }

        // A cycle group is exactly a set of entries that all reach each other.
        let cycles = graph.cycles();
        let mut in_cycle = vec![false; n];
        for members in &cycles {
            for &m in members {
                assert!(!in_cycle[m], "round {round}: entry in two cycles");
                in_cycle[m] = true;
                for &other in members {
                    assert!(reference_reach(n, &edges, m).contains(&other), "round {round}");
                }
            }
        }
        for i in 0..n {
            let loops_back = graph.successors(i).iter().any(|&s| reference_reach(n, &edges, s).contains(&i));
            assert_eq!(in_cycle[i], loops_back, "round {round}: entry {i}");
        }

        // Unreachable is the complement of everything the entry points reach.
        let mut reached = BTreeSet::new();
        for p in graph.entry_points() {
            reached.extend(reference_reach(n, &edges, p));
        }
        let expected_unreachable: Vec<usize> = (0..n).filter(|i| !reached.contains(i)).collect();
        assert_eq!(graph.unreachable(), expected_unreachable, "round {round}");
        assert!(graph.entry_points().contains(&0));
        for r in graph.roots() {
            assert!(graph.predecessors(r).iter().all(|&p| p == r));
            assert!(graph.entry_points().contains(&r));
        }
    }
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

#[test]
fn clean_dialogue_has_no_issues() {
    let doc = doc_of(vec![
        DialogueEntry { effects: strings(&["gold = 3"]), next_id: Some("b".into()), ..entry("a", "A", "hello") },
        DialogueEntry { choices: vec![choice("Pay", Some("c"), Some("gold >= 3")), choice("Leave", None, None)], ..entry("b", "B", "toll") },
        entry("c", "B", "thanks"),
    ]);
    assert_eq!(dlg::validate_graph(&doc), Vec::new());
    assert_eq!(dlg::error_messages(&doc), Vec::<String>::new());
    assert_eq!(dlg::validate_graph(&CodexDoc::new("empty")), Vec::new());
}

#[test]
fn validation_reports_every_code_in_order() {
    let doc = doc_of(vec![
        // 0: choices and next_id, an empty choice with a broken target, a choice with a bad condition
        DialogueEntry {
            next_id: Some("b".into()),
            choices: vec![choice("", Some("ghost"), None), choice("Fine", Some("b"), Some("3 +"))],
            ..entry("a", "A", "Hi")
        },
        // 1: empty line and broken next_id
        DialogueEntry { next_id: Some("nope".into()), ..entry("b", "B", "  ") },
        // 2: empty id
        entry(" ", "C", "who am I"),
        // 3: duplicate id, bad condition, bad effect
        DialogueEntry { condition: Some(") 1".into()), effects: strings(&["gold ="]), ..entry("a", "A", "again") },
        // 4, 5: a loop nothing leads to and that cannot be left
        linear("loop1", Some("loop2")),
        linear("loop2", Some("loop1")),
        // 6: a loop with a way out
        DialogueEntry { choices: vec![choice("Again", Some("hub"), None), choice("Leave", None, None)], ..entry("hub", "H", "More?") },
        // 7: reads a variable nothing sets
        DialogueEntry { condition: Some("courage > 2".into()), ..entry("v", "V", "brave") },
    ]);
    let issues = dlg::validate_graph(&doc);
    let summary: Vec<(IssueCode, usize, Option<usize>)> = issues.iter().map(|i| (i.code, i.entry_index, i.choice_index)).collect();
    assert_eq!(
        summary,
        vec![
            (IssueCode::EmptyLine, 1, None),
            (IssueCode::EmptyId, 2, None),
            (IssueCode::DuplicateId, 3, None),
            (IssueCode::ChoicesAndNext, 0, None),
            (IssueCode::EmptyChoice, 0, Some(0)),
            (IssueCode::BrokenChoiceTarget, 0, Some(0)),
            (IssueCode::BadCondition, 0, Some(1)),
            (IssueCode::BrokenNext, 1, None),
            (IssueCode::BadCondition, 3, None),
            (IssueCode::BadEffect, 3, None),
            (IssueCode::Unreachable, 4, None),
            (IssueCode::Unreachable, 5, None),
            (IssueCode::EndlessLoop, 4, None),
            (IssueCode::Cycle, 6, None),
            (IssueCode::UnsetVariable, 7, None),
        ]
    );

    // Every code of the engine is exercised by this document.
    let seen: BTreeSet<IssueCode> = issues.iter().map(|i| i.code).collect();
    assert_eq!(seen, IssueCode::ALL.into_iter().collect::<BTreeSet<_>>());
    assert_eq!(IssueCode::ALL.len(), 13);

    for issue in &issues {
        assert_eq!(issue.severity, issue.code.severity());
        assert_eq!(issue.entry_id, doc.dialogues[issue.entry_index].id);
        assert!(!issue.message.is_empty());
    }
    let severity_of = |code: IssueCode| issues.iter().find(|i| i.code == code).map(|i| i.severity);
    for code in [
        IssueCode::EmptyId,
        IssueCode::DuplicateId,
        IssueCode::EmptyLine,
        IssueCode::BrokenNext,
        IssueCode::BrokenChoiceTarget,
        IssueCode::BadCondition,
        IssueCode::BadEffect,
    ] {
        assert_eq!(severity_of(code), Some(Severity::Error), "{code}");
    }
    for code in [IssueCode::ChoicesAndNext, IssueCode::EmptyChoice, IssueCode::Unreachable, IssueCode::EndlessLoop] {
        assert_eq!(severity_of(code), Some(Severity::Warning), "{code}");
    }
    for code in [IssueCode::Cycle, IssueCode::UnsetVariable] {
        assert_eq!(severity_of(code), Some(Severity::Info), "{code}");
    }

    let message = |n: usize| issues[n].message.as_str();
    assert_eq!(message(0), "dialogue `b` has empty line");
    assert_eq!(message(1), "dialogue entry has empty id");
    assert_eq!(message(2), "duplicate dialogue id `a`");
    assert_eq!(message(3), "dialogue `a` has both choices and next_id `b`; next_id is ignored");
    assert_eq!(message(4), "dialogue `a` choice 1 has empty text");
    assert_eq!(message(5), "dialogue `a` choice 1 references missing target `ghost`");
    assert!(message(6).starts_with("dialogue `a` choice 2 has invalid condition `3 +`: "));
    assert_eq!(message(7), "dialogue `b` references missing next_id `nope`");
    assert!(message(8).starts_with("dialogue `a` has invalid condition `) 1`: "));
    assert_eq!(message(9), "dialogue `a` has invalid effect `gold =`: `gold =` has no value");
    assert_eq!(message(10), "dialogue `loop1` cannot be reached from any entry point");
    assert_eq!(message(11), "dialogue `loop2` cannot be reached from any entry point");
    assert_eq!(message(12), "dialogue `loop1` is in a loop with no way out (loop1, loop2)");
    assert_eq!(message(13), "dialogue `hub` is in a loop (hub)");
    assert_eq!(message(14), "variable `courage` is read by dialogue `v` but never set by an effect");

    // The plain list of the engine bridge carries the error-level messages, in the same order.
    let errors: Vec<String> = issues.iter().filter(|i| i.severity == Severity::Error).map(|i| i.message.clone()).collect();
    assert_eq!(errors.len(), 8);
    assert_eq!(dlg::error_messages(&doc), errors);
    assert_eq!(validate_dialogues(&doc), errors);
}

#[test]
fn issue_codes_serialize_as_their_names() {
    for code in IssueCode::ALL {
        assert_eq!(serde_json::to_value(code).unwrap(), json!(code.as_str()));
        assert_eq!(code.to_string(), code.as_str());
        assert_eq!(serde_json::from_value::<IssueCode>(json!(code.as_str())).unwrap(), code);
    }
    let names: Vec<&str> = IssueCode::ALL.iter().map(|c| c.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "empty-id", "duplicate-id", "empty-line", "broken-next", "choices-and-next", "bad-condition", "bad-effect",
            "empty-choice", "broken-choice-target", "unreachable", "endless-loop", "cycle", "unset-variable",
        ]
    );
    let doc = doc_of(vec![DialogueEntry { next_id: Some("zz".into()), ..entry("d1", "NPC", "Hello") }]);
    assert_eq!(
        serde_json::to_value(dlg::validate_graph(&doc)).unwrap(),
        json!([{
            "severity": "error",
            "code": "broken-next",
            "entry_index": 0,
            "entry_id": "d1",
            "choice_index": null,
            "message": "dialogue `d1` references missing next_id `zz`",
        }])
    );
}

#[test]
fn legacy_validation_messages_are_unchanged() {
    let mut doc = CodexDoc::new("Story");
    doc.add_dialogue("", "A", "no id", None);
    doc.add_dialogue("d1", "A", "hi", Some("zz".into()));
    doc.add_dialogue("d1", "B", "", None);
    doc.add_dialogue("d2", "B", "fine", Some("d1".into()));
    assert_eq!(
        validate_dialogues(&doc),
        strings(&[
            "dialogue entry has empty id",
            "duplicate dialogue id `d1`",
            "dialogue `d1` has empty line",
            "dialogue `d1` references missing next_id `zz`",
        ])
    );
}

#[test]
fn loops_with_an_exit_are_only_a_hint() {
    // A conditional branching entry can end the conversation, so the loop can be left.
    let mut doc = doc_of(vec![
        DialogueEntry { choices: vec![choice("Again", Some("b"), None)], ..entry("a", "A", "one") },
        linear("b", Some("a")),
    ]);
    let codes = |doc: &CodexDoc| dlg::validate_graph(doc).iter().map(|i| i.code).collect::<Vec<_>>();
    assert_eq!(codes(&doc), vec![IssueCode::EndlessLoop]);
    doc.dialogues[0].condition = Some("1".into());
    assert_eq!(codes(&doc), vec![IssueCode::Cycle]);
    doc.dialogues[0].condition = None;
    doc.dialogues[0].choices.push(choice("Out", Some("gone"), None));
    assert_eq!(codes(&doc), vec![IssueCode::BrokenChoiceTarget, IssueCode::Cycle]);
    doc.dialogues[0].choices[1].next_id = None;
    assert_eq!(codes(&doc), vec![IssueCode::Cycle]);
}

// ---------------------------------------------------------------------------
// Play-test runner
// ---------------------------------------------------------------------------

/// A toll gate: effects on entry, conditional choices, a conditional entry that is skipped.
fn gate_doc() -> CodexDoc {
    doc_of(vec![
        DialogueEntry { effects: strings(&["visits += 1", "gold = 12"]), next_id: Some("toll".into()), ..entry("gate", "GUARD", "Halt.") },
        DialogueEntry {
            choices: vec![
                choice("Pay the toll.", Some("paid"), Some("gold >= 10")),
                choice("Show the royal seal.", Some("seal"), Some("has_seal")),
                choice("Turn back.", None, None),
                choice("Bribe him properly.", Some("paid"), Some("gold >= 100")),
            ],
            ..entry("toll", "GUARD", "The toll is ten gold.")
        },
        DialogueEntry { effects: strings(&["gold -= 10", "paid_toll = 1"]), next_id: Some("vip".into()), ..entry("paid", "GUARD", "Pass, friend.") },
        DialogueEntry {
            condition: Some("gold >= 50".into()),
            effects: strings(&["gold -= 50"]),
            next_id: Some("bye".into()),
            ..entry("vip", "GUARD", "A rich one! Take the fast lane.")
        },
        DialogueEntry { effects: strings(&["visits *= 3"]), ..entry("bye", "", "The gate creaks open.") },
        DialogueEntry { next_id: Some("bye".into()), ..entry("seal", "GUARD", "Forgive me, my lord.") },
    ])
}

fn line_event(entry_index: usize, entry_id: &str, speaker: &str, text: &str) -> TranscriptEvent {
    TranscriptEvent::Line { entry_index, entry_id: entry_id.into(), speaker: speaker.into(), text: text.into() }
}

#[test]
fn runner_plays_a_branching_scene_with_conditions_and_effects() {
    let doc = gate_doc();
    let mut run = DialogueRunner::start(&doc, "gate", BTreeMap::new()).unwrap();
    assert_eq!(run.state(), RunState::Line);
    assert_eq!(run.current().map(|e| e.id.as_str()), Some("gate"));
    assert_eq!(run.current_index(), Some(0));
    assert_eq!(run.vars(), &vars(&[("gold", 12.0), ("visits", 1.0)]));
    assert_eq!(run.choices(), Vec::new());
    assert!(!run.is_finished());
    assert_eq!(run.choose(0), Err(RunError::NotAtChoice));

    assert_eq!(run.advance(), Ok(RunState::Choice));
    assert_eq!(run.current().map(|e| e.id.as_str()), Some("toll"));
    // Only the choices whose condition holds, with their original indices.
    assert_eq!(
        run.choices(),
        vec![
            AvailableChoice { index: 0, text: "Pay the toll.".into(), next_id: Some("paid".into()) },
            AvailableChoice { index: 2, text: "Turn back.".into(), next_id: None },
        ]
    );
    // Refused calls change nothing.
    assert_eq!(run.advance(), Err(RunError::NotAtLine));
    assert_eq!(run.choose(1), Err(RunError::ChoiceUnavailable(1)));
    assert_eq!(run.choose(3), Err(RunError::ChoiceUnavailable(3)));
    assert_eq!(run.choose(4), Err(RunError::NoSuchChoice(4)));
    assert_eq!(run.state(), RunState::Choice);
    assert_eq!(run.transcript().len(), 2);
    assert_eq!(run.steps(), 2);

    assert_eq!(run.choose(0), Ok(RunState::Line));
    assert_eq!(run.current().map(|e| e.id.as_str()), Some("paid"));
    assert_eq!(run.vars(), &vars(&[("gold", 2.0), ("paid_toll", 1.0), ("visits", 1.0)]));

    // `vip` needs 50 gold: it is skipped, its effect does not run, and the flow goes on to `bye`.
    assert_eq!(run.advance(), Ok(RunState::Line));
    assert_eq!(run.current().map(|e| e.id.as_str()), Some("bye"));
    assert_eq!(run.current_index(), Some(4));

    assert_eq!(run.advance(), Ok(RunState::Finished));
    assert!(run.is_finished());
    assert_eq!(run.current(), None);
    assert_eq!(run.current_index(), None);
    assert_eq!(run.choices(), Vec::new());
    assert_eq!(run.advance(), Err(RunError::Finished));
    assert_eq!(run.choose(0), Err(RunError::Finished));

    assert_eq!(run.vars(), &vars(&[("gold", 2.0), ("paid_toll", 1.0), ("visits", 3.0)]));
    assert_eq!(run.steps(), 5);
    assert_eq!(run.problems(), &[] as &[String]);
    assert_eq!(
        run.transcript(),
        &[
            line_event(0, "gate", "GUARD", "Halt."),
            line_event(1, "toll", "GUARD", "The toll is ten gold."),
            TranscriptEvent::Choice { entry_index: 1, choice_index: 0, text: "Pay the toll.".into() },
            line_event(2, "paid", "GUARD", "Pass, friend."),
            line_event(4, "bye", "", "The gate creaks open."),
        ]
    );
    assert_eq!(
        run.transcript_text(),
        "GUARD: Halt.\nGUARD: The toll is ten gold.\n> Pay the toll.\nGUARD: Pass, friend.\nThe gate creaks open."
    );
}

#[test]
fn runner_follows_other_branches_and_initial_variables() {
    let doc = gate_doc();

    // The seal opens the second choice.
    let mut run = DialogueRunner::start(&doc, "gate", vars(&[("has_seal", 1.0), ("visits", 4.0)])).unwrap();
    assert_eq!(run.advance(), Ok(RunState::Choice));
    assert_eq!(run.choices().iter().map(|c| c.index).collect::<Vec<_>>(), vec![0, 1, 2]);
    assert_eq!(run.choose(1), Ok(RunState::Line));
    assert_eq!(run.advance(), Ok(RunState::Line));
    assert_eq!(run.advance(), Ok(RunState::Finished));
    assert_eq!(run.vars(), &vars(&[("gold", 12.0), ("has_seal", 1.0), ("visits", 15.0)]));
    assert_eq!(
        run.transcript_text(),
        "GUARD: Halt.\nGUARD: The toll is ten gold.\n> Show the royal seal.\nGUARD: Forgive me, my lord.\nThe gate creaks open."
    );

    // A choice without target ends the conversation.
    let mut run = DialogueRunner::start(&doc, "gate", BTreeMap::new()).unwrap();
    run.advance().unwrap();
    assert_eq!(run.choose(2), Ok(RunState::Finished));
    assert_eq!(run.transcript().last(), Some(&TranscriptEvent::Choice { entry_index: 1, choice_index: 2, text: "Turn back.".into() }));
    assert_eq!(run.transcript().len(), 3);

    // "Play from here" in the middle, rich enough for the conditional entry.
    let mut run = DialogueRunner::start(&doc, "paid", vars(&[("gold", 75.0)])).unwrap();
    assert_eq!(run.vars(), &vars(&[("gold", 65.0), ("paid_toll", 1.0)]));
    assert_eq!(run.advance(), Ok(RunState::Line));
    assert_eq!(run.current().map(|e| e.id.as_str()), Some("vip"));
    assert_eq!(run.vars(), &vars(&[("gold", 15.0), ("paid_toll", 1.0)]));
    assert_eq!(run.advance(), Ok(RunState::Line));
    assert_eq!(run.advance(), Ok(RunState::Finished));
    assert_eq!(run.vars(), &vars(&[("gold", 15.0), ("paid_toll", 1.0), ("visits", 0.0)]));
    assert_eq!(run.transcript_text(), "GUARD: Pass, friend.\nGUARD: A rich one! Take the fast lane.\nThe gate creaks open.");
}

#[test]
fn runner_reports_stuck_unknown_and_broken_states() {
    assert_eq!(DialogueRunner::start(&gate_doc(), "nope", BTreeMap::new()).err(), Some(RunError::UnknownEntry("nope".into())));
    assert_eq!(DialogueRunner::start(&gate_doc(), "", BTreeMap::new()).err(), Some(RunError::UnknownEntry(String::new())));
    assert_eq!(DialogueRunner::start(&CodexDoc::new("empty"), "a", BTreeMap::new()).err(), Some(RunError::UnknownEntry("a".into())));

    // No choice passes its condition: an explicit state, with the entry still on screen.
    let doc = doc_of(vec![DialogueEntry { choices: vec![choice("A", None, Some("0")), choice("B", None, Some("never_set"))], ..entry("s", "S", "Well?") }]);
    let mut run = DialogueRunner::start(&doc, "s", BTreeMap::new()).unwrap();
    assert_eq!(run.state(), RunState::Stuck);
    assert!(run.is_finished());
    assert_eq!(run.current().map(|e| e.id.as_str()), Some("s"));
    assert_eq!(run.choices(), Vec::new());
    assert_eq!(run.choose(0), Err(RunError::ChoiceUnavailable(0)));
    assert_eq!(run.choose(5), Err(RunError::NoSuchChoice(5)));
    assert_eq!(run.advance(), Err(RunError::Finished));

    // A branching entry whose own condition is false ends the conversation.
    let doc = doc_of(vec![
        linear("a", Some("b")),
        DialogueEntry { condition: Some("0".into()), choices: vec![choice("x", Some("a"), None)], ..entry("b", "B", "hidden") },
    ]);
    let mut run = DialogueRunner::start(&doc, "a", BTreeMap::new()).unwrap();
    assert_eq!(run.advance(), Ok(RunState::Finished));
    assert_eq!(run.transcript().len(), 1);
    assert_eq!(run.steps(), 2);

    // Failing effects and broken links are reported; the effects that work still apply.
    let doc = doc_of(vec![DialogueEntry {
        effects: strings(&["gold = 1", "gold /= 0", "oops", "gold += 2"]),
        next_id: Some("ghost".into()),
        ..entry("a", "A", "hi")
    }]);
    let mut run = DialogueRunner::start(&doc, "a", vars(&[("x", f64::NAN), ("y", f64::INFINITY), ("z", 1.0)])).unwrap();
    assert_eq!(run.vars(), &vars(&[("gold", 3.0), ("x", 0.0), ("y", 0.0), ("z", 1.0)]));
    assert_eq!(run.advance(), Ok(RunState::Finished));
    assert_eq!(
        run.problems(),
        &strings(&[
            "initial variable `x` is not a finite number; using 0",
            "initial variable `y` is not a finite number; using 0",
            "dialogue `a` effect `gold /= 0` failed: division by zero",
            "dialogue `a` effect `oops` failed: expected `=`, `+=`, `-=`, `*=` or `/=` after `oops`",
            "dialogue `a` links to missing entry `ghost`",
        ])[..]
    );
}

#[test]
fn runner_keeps_its_own_copy_of_the_dialogue() {
    let mut doc = gate_doc();
    let mut run = DialogueRunner::start(&doc, "gate", BTreeMap::new()).unwrap();
    doc.dialogues.clear();
    assert_eq!(run.advance(), Ok(RunState::Choice));
    assert_eq!(run.choose(0), Ok(RunState::Line));
    assert_eq!(run.current().map(|e| e.line.as_str()), Some("Pass, friend."));

    // Ids that are used twice resolve to the first entry, as everywhere else.
    let doc = doc_of(vec![linear("a", Some("b")), entry("b", "FIRST", "one"), entry("b", "SECOND", "two")]);
    let mut run = DialogueRunner::start(&doc, "a", BTreeMap::new()).unwrap();
    run.advance().unwrap();
    assert_eq!(run.current_index(), Some(1));
}

#[test]
fn runner_step_limit_stops_endless_loops() {
    // Two linear entries that lead to each other.
    let doc = doc_of(vec![
        DialogueEntry { effects: strings(&["n += 1"]), next_id: Some("b".into()), ..entry("a", "A", "ping") },
        linear("b", Some("a")),
    ]);
    let mut run = DialogueRunner::start_with_limit(&doc, "a", BTreeMap::new(), 5).unwrap();
    let mut calls = 0;
    while !run.is_finished() {
        run.advance().unwrap();
        calls += 1;
        assert!(calls < 100, "the runner must stop by itself");
    }
    assert_eq!(calls, 5);
    assert_eq!(run.state(), RunState::StepLimit);
    assert_eq!(run.steps(), 5);
    assert_eq!(run.current(), None);
    assert_eq!(run.vars(), &vars(&[("n", 3.0)]));
    let ids: Vec<&str> = run
        .transcript()
        .iter()
        .map(|event| match event {
            TranscriptEvent::Line { entry_id, .. } => entry_id.as_str(),
            TranscriptEvent::Choice { .. } => "?",
        })
        .collect();
    assert_eq!(ids, vec!["a", "b", "a", "b", "a"]);
    assert_eq!(run.advance(), Err(RunError::Finished));
    assert_eq!(run.choose(0), Err(RunError::Finished));

    // The default limit.
    let mut run = DialogueRunner::start(&doc, "a", BTreeMap::new()).unwrap();
    let mut calls = 0usize;
    while !run.is_finished() {
        run.advance().unwrap();
        calls += 1;
        assert!(calls <= 2 * dlg::DEFAULT_STEP_LIMIT, "the runner must stop by itself");
    }
    assert_eq!(run.state(), RunState::StepLimit);
    assert_eq!(run.steps(), dlg::DEFAULT_STEP_LIMIT);
    assert_eq!(run.transcript().len(), dlg::DEFAULT_STEP_LIMIT);
    assert_eq!(run.vars(), &vars(&[("n", (dlg::DEFAULT_STEP_LIMIT / 2) as f64)]));

    // A loop of entries that are all skipped never shows anything: one call, no hang.
    let doc = doc_of(vec![
        DialogueEntry { condition: Some("0".into()), next_id: Some("b".into()), ..entry("a", "A", "never") },
        DialogueEntry { condition: Some("unset".into()), next_id: Some("a".into()), ..entry("b", "B", "never") },
    ]);
    let run = DialogueRunner::start(&doc, "a", BTreeMap::new()).unwrap();
    assert_eq!(run.state(), RunState::StepLimit);
    assert!(run.is_finished());
    assert_eq!(run.steps(), dlg::DEFAULT_STEP_LIMIT);
    assert_eq!(run.transcript(), &[] as &[TranscriptEvent]);

    // A hub that leads back to itself through a choice.
    let doc = doc_of(vec![DialogueEntry { choices: vec![choice("Again", Some("hub"), None)], ..entry("hub", "H", "More?") }]);
    let mut run = DialogueRunner::start_with_limit(&doc, "hub", BTreeMap::new(), 3).unwrap();
    assert_eq!(run.choose(0), Ok(RunState::Choice));
    assert_eq!(run.choose(0), Ok(RunState::Choice));
    assert_eq!(run.choose(0), Ok(RunState::StepLimit));
    assert_eq!(run.transcript().len(), 6);
    assert_eq!(run.choose(0), Err(RunError::Finished));

    let run = DialogueRunner::start_with_limit(&doc, "hub", BTreeMap::new(), 0).unwrap();
    assert_eq!(run.state(), RunState::StepLimit);
    assert_eq!(run.steps(), 0);
    assert_eq!(run.transcript(), &[] as &[TranscriptEvent]);
}

// ---------------------------------------------------------------------------
// Editing
// ---------------------------------------------------------------------------

fn ids(doc: &CodexDoc) -> Vec<&str> {
    doc.dialogues.iter().map(|e| e.id.as_str()).collect()
}

#[test]
fn added_entries_get_generated_unique_ids() {
    let mut doc = CodexDoc::new("Story");
    assert_eq!(dlg::next_entry_id(&doc), "d01");
    assert_eq!(dlg::add_entry(&mut doc, "CAPTAIN", "Ahoy."), 0);
    assert_eq!(dlg::add_entry(&mut doc, "", ""), 1);
    assert_eq!(doc.dialogues, vec![entry("d01", "CAPTAIN", "Ahoy."), entry("d02", "", "")]);

    let doc = doc_of(["d07", "d3", "dx", "D99", "d", "d-1", "intro", "d 9"].iter().map(|id| entry(id, "", "x")).collect());
    assert_eq!(dlg::next_entry_id(&doc), "d08");
    let doc = doc_of(vec![entry("d007", "", "x")]);
    assert_eq!(dlg::next_entry_id(&doc), "d08");
    let doc = doc_of(vec![entry("d99", "", "x")]);
    assert_eq!(dlg::next_entry_id(&doc), "d100");
    // The counter cannot overflow: the first free id is used instead.
    let doc = doc_of(vec![entry("d18446744073709551615", "", "x"), entry("d01", "", "x")]);
    assert_eq!(dlg::next_entry_id(&doc), "d02");
}

#[test]
fn add_after_splices_into_a_chain_and_duplicate_copies_links() {
    let mut doc = doc_of(vec![linear("a", Some("c")), linear("c", None)]);
    assert_eq!(dlg::add_entry_after(&mut doc, 0, "S", "mid"), Ok(1));
    assert_eq!(
        doc.dialogues,
        vec![linear("a", Some("d01")), DialogueEntry { next_id: Some("c".into()), ..entry("d01", "S", "mid") }, linear("c", None)]
    );
    // After the last entry of a chain: the chain simply grows.
    assert_eq!(dlg::add_entry_after(&mut doc, 2, "S", "end"), Ok(3));
    assert_eq!(doc.dialogues[2].next_id.as_deref(), Some("d02"));
    assert_eq!(doc.dialogues[3], entry("d02", "S", "end"));

    // A branching entry keeps its links; the new entry is only placed after it.
    let mut doc = doc_of(vec![DialogueEntry { choices: vec![choice("go", Some("b"), None)], ..entry("a", "A", "hi") }, linear("b", None)]);
    let before = doc.dialogues[0].clone();
    assert_eq!(dlg::add_entry_after(&mut doc, 0, "S", "aside"), Ok(1));
    assert_eq!(doc.dialogues[0], before);
    assert_eq!(doc.dialogues[1], entry("d01", "S", "aside"));
    assert_eq!(dlg::add_entry_after(&mut doc, 3, "S", "x"), Err(EditError::EntryOutOfRange(3)));
    assert_eq!(doc.dialogues.len(), 3);

    let original = DialogueEntry {
        condition: Some("gold > 1".into()),
        effects: strings(&["gold -= 1"]),
        tags: strings(&["shop"]),
        notes: "note".into(),
        choices: vec![choice("buy", Some("b"), Some("gold > 5")), choice("leave", None, None)],
        ..entry("a", "MERCHANT", "Wares?")
    };
    let mut doc = doc_of(vec![original.clone(), linear("b", Some("a"))]);
    assert_eq!(dlg::duplicate_entry(&mut doc, 0), Ok(1));
    assert_eq!(ids(&doc), vec!["a", "d01", "b"]);
    assert_eq!(doc.dialogues[1], DialogueEntry { id: "d01".into(), ..original.clone() });
    assert_eq!(doc.dialogues[0], original);
    assert_eq!(dlg::duplicate_entry(&mut doc, 3), Err(EditError::EntryOutOfRange(3)));
}

#[test]
fn delete_clears_every_reference() {
    let mut doc = doc_of(vec![
        linear("a", Some("b")),
        linear("b", Some("c")),
        DialogueEntry {
            next_id: Some("b".into()),
            choices: vec![choice("one", Some("b"), None), choice("two", Some("a"), None), choice("three", Some("b"), Some("x > 1"))],
            ..entry("c", "C", "pick")
        },
        linear("d", Some("b")),
    ]);
    let removed = dlg::delete_entry(&mut doc, 1).unwrap();
    assert_eq!(removed, DeletedEntry { entry: linear("b", Some("c")), cleared_links: 5 });
    assert_eq!(
        doc.dialogues,
        vec![
            linear("a", None),
            DialogueEntry {
                next_id: None,
                choices: vec![choice("one", None, None), choice("two", Some("a"), None), choice("three", None, Some("x > 1"))],
                ..entry("c", "C", "pick")
            },
            linear("d", None),
        ]
    );
    assert_eq!(dlg::delete_entry(&mut doc, 3), Err(EditError::EntryOutOfRange(3)));
    assert_eq!(doc.dialogues.len(), 3);

    // While another entry still carries the id, links to it stay: they resolve to that entry.
    let mut doc = doc_of(vec![linear("x", Some("dup")), entry("dup", "", "first"), entry("dup", "", "second")]);
    assert_eq!(dlg::delete_entry(&mut doc, 1).map(|d| d.cleared_links), Ok(0));
    assert_eq!(doc.dialogues[0].next_id.as_deref(), Some("dup"));
    assert_eq!(dlg::delete_entry(&mut doc, 1).map(|d| d.cleared_links), Ok(1));
    assert_eq!(doc.dialogues, vec![linear("x", None)]);

    // An entry that links to itself.
    let mut doc = doc_of(vec![linear("solo", Some("solo"))]);
    assert_eq!(dlg::delete_entry(&mut doc, 0), Ok(DeletedEntry { entry: linear("solo", Some("solo")), cleared_links: 0 }));
    assert!(doc.dialogues.is_empty());
}

#[test]
fn rename_updates_every_reference() {
    let mut doc = doc_of(vec![
        linear("a", Some("b")),
        DialogueEntry { choices: vec![choice("again", Some("b"), None), choice("on", Some("c"), None)], ..entry("b", "B", "hub") },
        linear("c", Some("b")),
    ]);
    assert_eq!(dlg::rename_entry(&mut doc, 1, "  hub "), Ok(3));
    assert_eq!(
        doc.dialogues,
        vec![
            linear("a", Some("hub")),
            DialogueEntry { choices: vec![choice("again", Some("hub"), None), choice("on", Some("c"), None)], ..entry("hub", "B", "hub") },
            linear("c", Some("hub")),
        ]
    );
    assert_eq!(dlg::validate_graph(&doc).iter().filter(|i| i.severity == Severity::Error).count(), 0);

    let before = doc.clone();
    assert_eq!(dlg::rename_entry(&mut doc, 0, ""), Err(EditError::EmptyId));
    assert_eq!(dlg::rename_entry(&mut doc, 0, " \t "), Err(EditError::EmptyId));
    assert_eq!(dlg::rename_entry(&mut doc, 0, "c"), Err(EditError::DuplicateId("c".into())));
    assert_eq!(dlg::rename_entry(&mut doc, 9, "z"), Err(EditError::EntryOutOfRange(9)));
    assert_eq!(dlg::rename_entry(&mut doc, 0, "a"), Ok(0));
    assert_eq!(doc, before);

    // Links follow the entry they resolve to: the first one with the id.
    let mut doc = doc_of(vec![linear("p", Some("q")), entry("q", "", "first"), entry("q", "", "second")]);
    assert_eq!(dlg::rename_entry(&mut doc, 2, "r"), Ok(0));
    assert_eq!(doc.dialogues[0].next_id.as_deref(), Some("q"));
    assert_eq!(dlg::rename_entry(&mut doc, 1, "z"), Ok(1));
    assert_eq!(doc.dialogues[0].next_id.as_deref(), Some("z"));
    assert_eq!(ids(&doc), vec!["p", "z", "r"]);
}

#[test]
fn move_reorders_without_touching_links() {
    let mut doc = doc_of(vec![linear("a", Some("b")), linear("b", Some("c")), linear("c", Some("d")), linear("d", None)]);
    let links = |doc: &CodexDoc| -> BTreeSet<(String, String)> {
        dlg::edges(doc).iter().map(|e| (doc.dialogues[e.from].id.clone(), doc.dialogues[e.to].id.clone())).collect()
    };
    let before = links(&doc);
    assert_eq!(dlg::move_entry(&mut doc, 0, 2), Ok(true));
    assert_eq!(ids(&doc), vec!["b", "c", "a", "d"]);
    assert_eq!(dlg::move_entry(&mut doc, 3, 0), Ok(true));
    assert_eq!(ids(&doc), vec!["d", "b", "c", "a"]);
    assert_eq!(dlg::move_entry(&mut doc, 1, 1), Ok(false));
    assert_eq!(dlg::move_entry(&mut doc, 0, 4), Err(EditError::EntryOutOfRange(4)));
    assert_eq!(dlg::move_entry(&mut doc, 7, 0), Err(EditError::EntryOutOfRange(7)));
    assert_eq!(ids(&doc), vec!["d", "b", "c", "a"]);
    assert_eq!(links(&doc), before);
}

#[test]
fn link_and_unlink_report_the_previous_target() {
    let mut doc = doc_of(vec![
        entry("a", "A", "one"),
        entry("b", "B", "two"),
        DialogueEntry { choices: vec![choice("x", None, None), choice("y", None, None)], ..entry("c", "C", "three") },
    ]);
    assert_eq!(dlg::link(&mut doc, 0, EdgeKind::Next, 1), Ok(None));
    assert_eq!(doc.dialogues[0].next_id.as_deref(), Some("b"));
    assert_eq!(dlg::link(&mut doc, 0, EdgeKind::Next, 2), Ok(Some("b".into())));
    assert_eq!(doc.dialogues[0].next_id.as_deref(), Some("c"));
    assert_eq!(dlg::unlink(&mut doc, 0, EdgeKind::Next), Ok(Some("c".into())));
    assert_eq!(dlg::unlink(&mut doc, 0, EdgeKind::Next), Ok(None));
    assert_eq!(doc.dialogues[0].next_id, None);
    // An entry may lead to itself.
    assert_eq!(dlg::link(&mut doc, 0, EdgeKind::Next, 0), Ok(None));
    assert_eq!(doc.dialogues[0].next_id.as_deref(), Some("a"));

    assert_eq!(dlg::link(&mut doc, 2, EdgeKind::Choice(1), 0), Ok(None));
    assert_eq!(doc.dialogues[2].choices, vec![choice("x", None, None), choice("y", Some("a"), None)]);
    assert_eq!(dlg::link(&mut doc, 2, EdgeKind::Choice(1), 1), Ok(Some("a".into())));
    assert_eq!(dlg::unlink(&mut doc, 2, EdgeKind::Choice(1)), Ok(Some("b".into())));
    assert_eq!(doc.dialogues[2].choices[1].next_id, None);

    let before = doc.clone();
    assert_eq!(dlg::link(&mut doc, 2, EdgeKind::Choice(5), 0), Err(EditError::ChoiceOutOfRange { entry: 2, choice: 5 }));
    assert_eq!(dlg::link(&mut doc, 2, EdgeKind::Next, 0), Err(EditError::EntryHasChoices(2)));
    assert_eq!(dlg::link(&mut doc, 0, EdgeKind::Next, 9), Err(EditError::EntryOutOfRange(9)));
    assert_eq!(dlg::link(&mut doc, 9, EdgeKind::Next, 0), Err(EditError::EntryOutOfRange(9)));
    assert_eq!(dlg::unlink(&mut doc, 2, EdgeKind::Choice(7)), Err(EditError::ChoiceOutOfRange { entry: 2, choice: 7 }));
    assert_eq!(dlg::unlink(&mut doc, 9, EdgeKind::Next), Err(EditError::EntryOutOfRange(9)));
    assert_eq!(doc, before);

    // A link is stored by id, so the target must be the entry its id resolves to.
    let mut doc = doc_of(vec![entry("a", "", "x"), entry("dup", "", "x"), entry("dup", "", "x"), entry(" ", "", "x")]);
    assert_eq!(dlg::link(&mut doc, 0, EdgeKind::Next, 2), Err(EditError::AmbiguousTarget("dup".into())));
    assert_eq!(dlg::link(&mut doc, 0, EdgeKind::Next, 3), Err(EditError::EmptyId));
    assert_eq!(doc.dialogues[0].next_id, None);
    assert_eq!(dlg::link(&mut doc, 0, EdgeKind::Next, 1), Ok(None));
}

#[test]
fn choices_can_be_added_removed_and_reordered() {
    let mut doc = doc_of(vec![linear("a", Some("b")), linear("b", None)]);
    // The first choice takes over the link of the linear entry.
    assert_eq!(dlg::add_choice(&mut doc, 0, "Yes"), Ok(0));
    assert_eq!(doc.dialogues[0].next_id, None);
    assert_eq!(doc.dialogues[0].choices, vec![choice("Yes", Some("b"), None)]);
    assert_eq!(dlg::add_choice(&mut doc, 0, "No"), Ok(1));
    assert_eq!(dlg::add_choice(&mut doc, 0, "Maybe"), Ok(2));
    assert_eq!(doc.dialogues[0].choices, vec![choice("Yes", Some("b"), None), choice("No", None, None), choice("Maybe", None, None)]);
    assert_eq!(dlg::add_choice(&mut doc, 9, "x"), Err(EditError::EntryOutOfRange(9)));

    assert_eq!(dlg::move_choice(&mut doc, 0, 0, 2), Ok(true));
    assert_eq!(doc.dialogues[0].choices.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), vec!["No", "Maybe", "Yes"]);
    assert_eq!(dlg::move_choice(&mut doc, 0, 1, 1), Ok(false));
    assert_eq!(dlg::move_choice(&mut doc, 0, 0, 3), Err(EditError::ChoiceOutOfRange { entry: 0, choice: 3 }));
    assert_eq!(dlg::move_choice(&mut doc, 0, 3, 0), Err(EditError::ChoiceOutOfRange { entry: 0, choice: 3 }));
    assert_eq!(dlg::move_choice(&mut doc, 1, 0, 0), Err(EditError::ChoiceOutOfRange { entry: 1, choice: 0 }));

    assert_eq!(dlg::set_choice_field(&mut doc, 0, 0, ChoiceField::Text("Nope".into())), Ok(true));
    assert_eq!(dlg::set_choice_field(&mut doc, 0, 0, ChoiceField::Text("Nope".into())), Ok(false));
    assert_eq!(dlg::set_choice_field(&mut doc, 0, 0, ChoiceField::Condition(Some("  gold > 1 ".into()))), Ok(true));
    assert_eq!(doc.dialogues[0].choices[0], choice("Nope", None, Some("gold > 1")));
    assert_eq!(dlg::set_choice_field(&mut doc, 0, 0, ChoiceField::Condition(Some("gold > 1".into()))), Ok(false));
    assert_eq!(dlg::set_choice_field(&mut doc, 0, 0, ChoiceField::Condition(Some("   ".into()))), Ok(true));
    assert_eq!(doc.dialogues[0].choices[0].condition, None);
    assert_eq!(dlg::set_choice_field(&mut doc, 0, 0, ChoiceField::Condition(None)), Ok(false));
    assert_eq!(dlg::set_choice_field(&mut doc, 0, 3, ChoiceField::Text("x".into())), Err(EditError::ChoiceOutOfRange { entry: 0, choice: 3 }));

    assert_eq!(dlg::remove_choice(&mut doc, 0, 1), Ok(choice("Maybe", None, None)));
    assert_eq!(dlg::remove_choice(&mut doc, 0, 5), Err(EditError::ChoiceOutOfRange { entry: 0, choice: 5 }));
    assert_eq!(dlg::remove_choice(&mut doc, 0, 1), Ok(choice("Yes", Some("b"), None)));
    assert_eq!(dlg::remove_choice(&mut doc, 0, 0), Ok(choice("Nope", None, None)));
    // Without choices the entry is linear again.
    assert!(!doc.dialogues[0].is_branching());
    assert_eq!(dlg::link(&mut doc, 0, EdgeKind::Next, 1), Ok(None));
}

#[test]
fn set_field_cleans_values_and_reports_changes() {
    let mut doc = doc_of(vec![entry("a", "A", "one")]);
    assert_eq!(dlg::set_field(&mut doc, 0, EntryField::Speaker("CAPTAIN".into())), Ok(true));
    assert_eq!(dlg::set_field(&mut doc, 0, EntryField::Speaker("CAPTAIN".into())), Ok(false));
    assert_eq!(dlg::set_field(&mut doc, 0, EntryField::Line("  Two lines\nkept as typed ".into())), Ok(true));
    assert_eq!(dlg::set_field(&mut doc, 0, EntryField::Condition(Some(" gold >= 10 ".into()))), Ok(true));
    assert_eq!(dlg::set_field(&mut doc, 0, EntryField::Condition(Some("gold >= 10".into()))), Ok(false));
    assert_eq!(dlg::set_field(&mut doc, 0, EntryField::Effects(strings(&[" gold -= 10 ", "", "  ", "paid = 1"]))), Ok(true));
    assert_eq!(dlg::set_field(&mut doc, 0, EntryField::Effects(strings(&["gold -= 10", "paid = 1"]))), Ok(false));
    assert_eq!(dlg::set_field(&mut doc, 0, EntryField::Tags(strings(&[" intro ", "harbour", "intro", " ", "start"]))), Ok(true));
    assert_eq!(dlg::set_field(&mut doc, 0, EntryField::Tags(strings(&["intro", "harbour", "start"]))), Ok(false));
    assert_eq!(dlg::set_field(&mut doc, 0, EntryField::Notes("check with Ana\n".into())), Ok(true));
    assert_eq!(
        doc.dialogues[0],
        DialogueEntry {
            id: "a".into(),
            speaker: "CAPTAIN".into(),
            line: "  Two lines\nkept as typed ".into(),
            next_id: None,
            choices: Vec::new(),
            condition: Some("gold >= 10".into()),
            effects: strings(&["gold -= 10", "paid = 1"]),
            tags: strings(&["intro", "harbour", "start"]),
            notes: "check with Ana\n".into(),
        }
    );
    assert_eq!(dlg::set_field(&mut doc, 0, EntryField::Condition(Some(" ".into()))), Ok(true));
    assert_eq!(doc.dialogues[0].condition, None);
    assert_eq!(dlg::set_field(&mut doc, 0, EntryField::Condition(None)), Ok(false));
    assert_eq!(dlg::set_field(&mut doc, 1, EntryField::Notes("x".into())), Err(EditError::EntryOutOfRange(1)));
}

#[test]
fn random_edits_keep_ids_unique_and_links_valid() {
    let mut rng = XorShift(0x2545_F491_4F6C_DD1D);
    let mut renamed = 0usize;
    for round in 0..150 {
        let mut doc = CodexDoc::new("Random");
        for step in 0..80 {
            let before = doc.clone();
            let len = doc.dialogues.len();
            let any = rng.below(len + 1);
            let other = rng.below(len + 1);
            let slot = if rng.chance(2) { EdgeKind::Next } else { EdgeKind::Choice(rng.below(3)) };
            let failed = match rng.below(12) {
                0 | 1 => {
                    let index = dlg::add_entry(&mut doc, "S", "text");
                    assert_eq!(index, len);
                    false
                }
                2 => dlg::add_entry_after(&mut doc, any, "S", "after").is_err(),
                3 => dlg::duplicate_entry(&mut doc, any).is_err(),
                4 => dlg::delete_entry(&mut doc, any).is_err(),
                5 => {
                    renamed += 1;
                    let new_id = if rng.chance(3) { doc.dialogues.get(other).map(|e| e.id.clone()).unwrap_or_default() } else { format!("r{renamed}") };
                    dlg::rename_entry(&mut doc, any, &new_id).is_err()
                }
                6 => dlg::move_entry(&mut doc, any, other).is_err(),
                7 | 8 => dlg::link(&mut doc, any, slot, other).is_err(),
                9 => dlg::unlink(&mut doc, any, slot).is_err(),
                10 => dlg::add_choice(&mut doc, any, "choice").is_err(),
                _ => {
                    if rng.chance(2) {
                        dlg::remove_choice(&mut doc, any, rng.below(3)).is_err()
                    } else {
                        dlg::move_choice(&mut doc, any, rng.below(3), rng.below(3)).is_err()
                    }
                }
            };
            if failed {
                assert_eq!(doc, before, "round {round} step {step}: a refused edit changed the document");
            }

            let unique: BTreeSet<&str> = doc.dialogues.iter().map(|e| e.id.as_str()).collect();
            assert_eq!(unique.len(), doc.dialogues.len(), "round {round} step {step}: ids repeat");
            for e in &doc.dialogues {
                assert!(!e.id.trim().is_empty());
                assert!(e.choices.is_empty() || e.next_id.is_none(), "round {round} step {step}: choices and next_id");
                for target in e.next_id.iter().chain(e.choices.iter().filter_map(|c| c.next_id.as_ref())) {
                    assert!(dlg::find_entry(&doc, target).is_some(), "round {round} step {step}: dangling link to `{target}`");
                }
            }
            assert_eq!(dlg::error_messages(&doc), Vec::<String>::new(), "round {round} step {step}");
        }
    }
}

// ---------------------------------------------------------------------------
// Graph layout
// ---------------------------------------------------------------------------

fn cell(entry_index: usize, column: usize, row: usize, reachable: bool) -> NodeLayout {
    NodeLayout { entry_index, column, row, reachable }
}

#[test]
fn layout_of_a_small_graph_has_exact_coordinates() {
    // start(0) -> left(1), right(2), merge(3); left -> merge; right -> merge; merge -> end(4);
    // end -> start (closes the loop), bye(5); loop_a(6) <-> loop_b(7) are unreachable.
    let doc = graph_doc();
    let nodes = dlg::layout(&doc);
    assert_eq!(
        nodes,
        vec![
            cell(0, 0, 0, true),
            cell(1, 1, 0, true),
            // `right` is discovered second: it opens the next row.
            cell(2, 1, 1, true),
            // `merge` sits after its longest way in (start -> left -> merge), not after the shortcut.
            cell(3, 2, 0, true),
            cell(4, 3, 0, true),
            cell(5, 4, 0, true),
            // The unreachable loop comes below everything else, columns counted from its first entry.
            cell(6, 0, 2, false),
            cell(7, 1, 2, false),
        ]
    );
    assert_eq!(dlg::layout_extent(&nodes), (5, 3));
    assert_eq!(dlg::layout_extent(&[]), (0, 0));
    assert_eq!(DialogueGraph::build(&doc).layout(), nodes);
    assert_eq!(dlg::layout(&doc.clone()), nodes);

    let origin = Vec2::new(10.0, 20.0);
    let size = Vec2::new(200.0, 80.0);
    assert_eq!(nodes[0].position(origin, size), Vec2::new(10.0, 20.0));
    assert_eq!(nodes[2].position(origin, size), Vec2::new(210.0, 100.0));
    assert_eq!(nodes[5].position(origin, size), Vec2::new(810.0, 20.0));
    assert_eq!(nodes[7].position(origin, size), Vec2::new(210.0, 180.0));
    // Non-finite inputs never leak into the view.
    assert_eq!(nodes[7].position(Vec2::new(f32::NAN, 5.0), Vec2::new(f32::INFINITY, 2.0)), Vec2::new(0.0, 9.0));
}

#[test]
fn layout_of_a_forest_with_two_roots() {
    // r1(0) -> a(1), b(3), c(4); a -> a1(2); c -> b; r2(5) -> c.
    let doc = doc_of(vec![
        DialogueEntry { choices: vec![choice("a", Some("a"), None), choice("b", Some("b"), None), choice("c", Some("c"), None)], ..entry("r1", "R", "pick") },
        linear("a", Some("a1")),
        linear("a1", None),
        linear("b", None),
        linear("c", Some("b")),
        linear("r2", Some("c")),
    ]);
    assert_eq!(
        dlg::layout(&doc),
        vec![
            cell(0, 0, 0, true),
            cell(1, 1, 0, true),
            cell(2, 2, 0, true),
            // r1 -> c -> b is longer than r1 -> b.
            cell(3, 2, 1, true),
            cell(4, 1, 2, true),
            cell(5, 0, 3, true),
        ]
    );

    // The short way in is found first, the long one still decides the column:
    // root(0) -> b(1), a(2); b -> v(4); a -> x(3) -> v.
    let doc = doc_of(vec![
        DialogueEntry { choices: vec![choice("b", Some("b"), None), choice("a", Some("a"), None)], ..entry("root", "R", "pick") },
        linear("b", Some("v")),
        linear("a", Some("x")),
        linear("x", Some("v")),
        linear("v", None),
    ]);
    assert_eq!(dlg::layout(&doc), vec![cell(0, 0, 0, true), cell(1, 1, 0, true), cell(2, 1, 1, true), cell(3, 2, 1, true), cell(4, 3, 0, true)]);

    // One entry, and an entry that only leads to itself.
    assert_eq!(dlg::layout(&doc_of(vec![linear("only", None)])), vec![cell(0, 0, 0, true)]);
    assert_eq!(dlg::layout(&doc_of(vec![linear("self", Some("self"))])), vec![cell(0, 0, 0, true)]);
    assert_eq!(dlg::layout(&CodexDoc::new("empty")), Vec::new());

    // A document that is one big loop starts at its first entry.
    let ring = doc_of(vec![linear("a", Some("b")), linear("b", Some("c")), linear("c", Some("a"))]);
    assert_eq!(dlg::layout(&ring), vec![cell(0, 0, 0, true), cell(1, 1, 0, true), cell(2, 2, 0, true)]);
}

#[test]
fn layout_invariants_hold_on_random_graphs() {
    let mut rng = XorShift(0xD1B5_4A32_D192_ED03);
    for round in 0..300 {
        let n = 1 + rng.below(16);
        let doc = random_doc(&mut rng, n);
        let graph = DialogueGraph::build(&doc);
        let nodes = dlg::layout(&doc);
        assert_eq!(nodes, dlg::layout(&doc), "round {round}: layout is not deterministic");
        assert_eq!(nodes.len(), n);

        let unreachable = graph.unreachable();
        let mut cells = BTreeSet::new();
        for (i, node) in nodes.iter().enumerate() {
            assert_eq!(node.entry_index, i);
            assert_eq!(node.reachable, !unreachable.contains(&i), "round {round}");
            assert!(cells.insert((node.column, node.row)), "round {round}: two entries share a cell");
            assert!(node.column < n && node.row < n);
        }
        // Rows are used without gaps, and every unreachable row is below every reachable one.
        let rows: BTreeSet<usize> = nodes.iter().map(|node| node.row).collect();
        assert_eq!(rows, (0..rows.len()).collect::<BTreeSet<_>>(), "round {round}");
        let last_reachable = nodes.iter().filter(|node| node.reachable).map(|node| node.row).max();
        let first_unreachable = nodes.iter().filter(|node| !node.reachable).map(|node| node.row).min();
        if let (Some(last), Some(first)) = (last_reachable, first_unreachable) {
            assert!(first > last, "round {round}: unreachable entries must come after the rest");
        }
        for r in graph.roots() {
            assert_eq!(nodes[r].column, 0, "round {round}: a root is not in the first column");
        }

        let reach: Vec<Vec<usize>> = (0..n).map(|i| graph.reachable_from(i)).collect();
        for e in graph.edges() {
            let (from, to) = (nodes[e.from], nodes[e.to]);
            // Outside a loop every link points to a later column.
            if from.reachable == to.reachable && !reach[e.to].contains(&e.from) {
                assert!(to.column > from.column, "round {round}: link {e:?} goes backwards");
            }
        }
        // A column is a depth: something one column to the left leads here.
        for node in &nodes {
            if node.column > 0 {
                let fed = graph.edges().iter().any(|e| e.to == node.entry_index && nodes[e.from].column + 1 == node.column && nodes[e.from].reachable == node.reachable);
                assert!(fed, "round {round}: entry {} hangs in column {}", node.entry_index, node.column);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Script format
// ---------------------------------------------------------------------------

fn block(entry: DialogueEntry) -> String {
    dlg::entries_to_script(&[entry])
}

fn round_trip(entries: &[DialogueEntry]) {
    let script = dlg::entries_to_script(entries);
    assert_eq!(dlg::parse_script(&script).as_deref(), Ok(entries), "script was:\n{script}");
}

#[test]
fn script_writes_the_documented_layout() {
    let doc = doc_of(vec![
        DialogueEntry {
            condition: Some("met_captain == 0".into()),
            effects: strings(&["met_captain = 1", "gold += 10"]),
            tags: strings(&["intro", "harbour"]),
            notes: "Keep this one short.".into(),
            choices: vec![
                choice("A friend.", Some("d03"), None),
                choice("None of your business.", Some("d04"), Some("gold >= 10")),
                choice("(walk away)", None, None),
            ],
            ..entry("d02", "CAPTAIN", "Who are you?")
        },
        DialogueEntry { next_id: Some("d04".into()), ..entry("d03", "", "The fog rolls in.") },
        entry("d04", "CAPTAIN", ""),
    ]);
    let script = dlg::to_script(&doc);
    assert_eq!(
        script,
        "[d02]\n\
         @if met_captain == 0\n\
         CAPTAIN: Who are you?\n\
         @do met_captain = 1\n\
         @do gold += 10\n\
         @tags intro, harbour\n\
         // Keep this one short.\n\
         * A friend. -> d03\n\
         * None of your business. -> d04 [if gold >= 10]\n\
         * (walk away)\n\
         \n\
         [d03]\n\
         : The fog rolls in.\n\
         -> d04\n\
         \n\
         [d04]\n\
         CAPTAIN:\n"
    );
    assert_eq!(dlg::parse_script(&script), Ok(doc.dialogues.clone()));
    assert_eq!(dlg::to_script(&CodexDoc::new("empty")), "");
    assert_eq!(dlg::parse_script(""), Ok(Vec::new()));
    assert_eq!(dlg::parse_script("\n  \n// only a comment\n"), Ok(Vec::new()));
}

#[test]
fn script_reads_what_a_writer_types() {
    let text = "\u{feff}// Harbour scene, draft 2\r\n\
        // (comments before the first entry are ignored)\r\n\
        \r\n\
        [d01]\r\n\
        CAPTAIN: Who goes there?\r\n\
        @do met_captain = 1\r\n\
        -> d02\r\n\
        \r\n\
        [ d02 ]\r\n\
        @if met_captain\r\n\
        @tags hub, start\r\n\
        @tags , late ,\r\n\
        CAPTAIN: State your business.\r\n\
        // TODO: record a gruffer take\r\n\
        //\r\n\
        //second paragraph\r\n\
        * I bring gold. -> d03 [if gold >= 10]\r\n\
        *Just looking [if curious] -> d04\r\n\
        * (leave)\r\n\
        \r\n\
        [d03]\r\n\
        The captain nods slowly.\r\n\
        @do gold -= 10\r\n\
        @do   trust += 1\r\n\
        \r\n\
        [d04]\r\n\
        \t  CAPTAIN  :   Then look: over there.   \r\n";
    let expected = vec![
        DialogueEntry { effects: strings(&["met_captain = 1"]), next_id: Some("d02".into()), ..entry("d01", "CAPTAIN", "Who goes there?") },
        DialogueEntry {
            condition: Some("met_captain".into()),
            tags: strings(&["hub", "start", "late"]),
            notes: "TODO: record a gruffer take\n\nsecond paragraph".into(),
            choices: vec![
                choice("I bring gold.", Some("d03"), Some("gold >= 10")),
                choice("Just looking", Some("d04"), Some("curious")),
                choice("(leave)", None, None),
            ],
            ..entry("d02", "CAPTAIN", "State your business.")
        },
        DialogueEntry { effects: strings(&["gold -= 10", "trust += 1"]), ..entry("d03", "", "The captain nods slowly.") },
        entry("d04", "CAPTAIN", "Then look: over there."),
    ];
    assert_eq!(dlg::parse_script(text), Ok(expected.clone()));
    // Old Mac line ends and plain `\n` read the same.
    assert_eq!(dlg::parse_script(&text.replace("\r\n", "\r")), Ok(expected.clone()));
    assert_eq!(dlg::parse_script(&text.replace("\r\n", "\n")), Ok(expected.clone()));

    // Writing it back gives the canonical form, which reads back unchanged.
    let canonical = dlg::entries_to_script(&expected);
    assert_eq!(
        canonical,
        "[d01]\nCAPTAIN: Who goes there?\n@do met_captain = 1\n-> d02\n\
         \n[d02]\n@if met_captain\nCAPTAIN: State your business.\n@tags hub, start, late\n\
         // TODO: record a gruffer take\n//\n// second paragraph\n\
         * I bring gold. -> d03 [if gold >= 10]\n* Just looking -> d04 [if curious]\n* (leave)\n\
         \n[d03]\n: The captain nods slowly.\n@do gold -= 10\n@do trust += 1\n\
         \n[d04]\nCAPTAIN: Then look: over there.\n"
    );
    assert_eq!(dlg::parse_script(&canonical), Ok(expected));

    // The parsed script is a valid dialogue as far as its own links go.
    let mut doc = CodexDoc::new("Harbour");
    doc.dialogues = dlg::parse_script(text).unwrap();
    assert_eq!(dlg::error_messages(&doc), Vec::<String>::new());
}

#[test]
fn script_escapes_ambiguous_characters() {
    let e = |speaker: &str, line: &str| entry("e", speaker, line);
    let cases: Vec<(DialogueEntry, &str)> = vec![
        // A colon in a speaker name; colons and arrows in the line need nothing.
        (e("Dr: Vey", "Time: 10:30 -> go"), "[e]\nDr\\: Vey: Time: 10:30 -> go\n"),
        // Reserved first characters.
        (e("*static*", "* not a choice"), "[e]\n\\*static*: * not a choice\n"),
        (e("", "* looks like a choice"), "[e]\n: * looks like a choice\n"),
        (e("[SYSTEM]", "[d99]"), "[e]\n\\[SYSTEM]: [d99]\n"),
        (e("@admin", "@do nothing"), "[e]\n\\@admin: @do nothing\n"),
        (e("->", "-> x"), "[e]\n\\->: -> x\n"),
        (e("//", "// x"), "[e]\n\\//: // x\n"),
        (e("A", ""), "[e]\nA:\n"),
        // Multi-line text stays on one script line.
        (e("", "First line.\nSecond line.\r\n\tIndented"), "[e]\n: First line.\\nSecond line.\\r\\n\\tIndented\n"),
        // Leading and trailing spaces survive the trimming of the line.
        (e(" A ", "  padded  "), "[e]\n\\sA\\s: \\s padded \\s\n"),
        (e("", "C:\\temp\\new"), "[e]\n: C:\\\\temp\\\\new\n"),
        (e("", "bell\u{7}"), "[e]\n: bell\\u{7}\n"),
        (e("", "\u{a0}x\u{2028}y"), "[e]\n: \\u{a0}x\\u{2028}y\n"),
        (e("Jos\u{e9}", "Ol\u{e1} \u{2014} tudo bem? \u{1F600}"), "[e]\nJos\u{e9}: Ol\u{e1} \u{2014} tudo bem? \u{1F600}\n"),
        // Choices: an arrow or `[if` inside the text, empty values, a condition with brackets.
        (DialogueEntry { choices: vec![choice("Go north -> east", Some("d09"), None)], ..e("", "") }, "[e]\n* Go north -\\> east -> d09\n"),
        (
            DialogueEntry { choices: vec![choice("Press [if] or [if you dare]", None, Some("x > 1"))], ..e("", "") },
            "[e]\n* Press \\[if] or \\[if you dare] [if x > 1]\n",
        ),
        (DialogueEntry { choices: vec![choice("", Some(""), None), choice("", None, None)], ..e("", "") }, "[e]\n* -> \\e\n*\n"),
        (
            DialogueEntry { choices: vec![choice("t", Some("x->y"), Some("a]b -> [if c]"))], ..e("", "") },
            "[e]\n* t -> x-\\>y [if a]b -\\> \\[if c]]\n",
        ),
        (DialogueEntry { choices: vec![choice("* starred ", None, None)], ..e("", "") }, "[e]\n* * starred\\s\n"),
        // Tags with commas and edge spaces, an empty tag.
        (DialogueEntry { tags: strings(&["a,b", " lead", ""]), ..e("", "") }, "[e]\n@tags a\\,b, \\slead, \\e\n"),
        // Notes keep their line structure.
        (DialogueEntry { notes: "line one\n\nline three".into(), ..e("", "") }, "[e]\n// line one\n//\n// line three\n"),
        (DialogueEntry { notes: "\n".into(), ..e("", "") }, "[e]\n//\n//\n"),
        // Explicitly empty values.
        (
            DialogueEntry { condition: Some(String::new()), effects: vec![String::new()], next_id: Some(String::new()), ..e("", "") },
            "[e]\n@if \\e\n@do \\e\n-> \\e\n",
        ),
        // Ids.
        (entry("a]b [x", "", ""), "[a]b [x]\n"),
        (entry("", "", ""), "[\\e]\n"),
        (entry(" d1 ", "", ""), "[\\sd1\\s]\n"),
        (entry("back\\", "", ""), "[back\\\\]\n"),
    ];
    for (entry, expected) in cases {
        let script = block(entry.clone());
        assert_eq!(script, expected);
        assert_eq!(dlg::parse_script(&script), Ok(vec![entry]), "script was:\n{script}");
    }

    // Escapes a writer may type by hand.
    assert_eq!(
        dlg::parse_script("[a]\n\\u{1F600}\\: x: y\\sz\\s\n* 100\\% \\-\\> sure \\[if not] -> b\\e\n"),
        Ok(vec![DialogueEntry { choices: vec![choice("100% -> sure [if not]", Some("b"), None)], ..entry("a", "\u{1F600}: x", "y z ") }])
    );
}

fn random_text(rng: &mut XorShift, max_len: usize) -> String {
    const ALPHABET: &[char] = &[
        'a', 'B', 'z', ' ', ' ', ':', '-', '>', '*', '[', ']', 'i', 'f', '@', '/', '\\', ',', '\n', '\r', '\t', '\u{e9}', '\u{65e5}',
        '\u{1F600}', '"', '\'', '\u{a0}', '\u{2028}', '\u{0}', '\u{7f}', 'e', 's', 'n', 'u', '{', '}', '#', '=', '.', '\u{feff}', '\u{85}',
        '\u{3000}', '(', ')', '1', '\u{2029}', '\u{b}',
    ];
    let len = rng.below(max_len + 1);
    (0..len).map(|_| ALPHABET[rng.below(ALPHABET.len())]).collect()
}

fn random_option(rng: &mut XorShift, max_len: usize) -> Option<String> {
    if rng.chance(2) { Some(random_text(rng, max_len)) } else { None }
}

fn random_entry(rng: &mut XorShift) -> DialogueEntry {
    DialogueEntry {
        id: random_text(rng, 6),
        speaker: random_text(rng, 8),
        line: random_text(rng, 14),
        next_id: random_option(rng, 6),
        choices: (0..rng.below(4)).map(|_| DialogueChoice { text: random_text(rng, 10), next_id: random_option(rng, 6), condition: random_option(rng, 8) }).collect(),
        condition: random_option(rng, 8),
        effects: (0..rng.below(3)).map(|_| random_text(rng, 8)).collect(),
        tags: (0..rng.below(4)).map(|_| random_text(rng, 5)).collect(),
        notes: random_text(rng, 12),
    }
}

#[test]
fn script_round_trips_random_entries() {
    let mut rng = XorShift(0x0123_4567_89AB_CDEF);
    for _ in 0..4000 {
        let entries: Vec<DialogueEntry> = (0..rng.below(4)).map(|_| random_entry(&mut rng)).collect();
        round_trip(&entries);
        // The script itself never contains a raw control character besides the line feed.
        let script = dlg::entries_to_script(&entries);
        assert!(script.chars().all(|c| c == '\n' || !c.is_control()), "raw control character in:\n{script}");
    }
}

#[test]
fn script_round_trips_real_documents() {
    for doc in [gate_doc(), graph_doc()] {
        let script = dlg::to_script(&doc);
        assert_eq!(dlg::parse_script(&script), Ok(doc.dialogues.clone()));
        // Writing the parsed entries again gives the same text.
        assert_eq!(dlg::entries_to_script(&dlg::parse_script(&script).unwrap()), script);
    }
}

#[test]
fn script_errors_carry_their_line() {
    let text = "oops before any entry\n\
        [d1]\n\
        BOB: hi\n\
        BOB: twice\n\
        @when x\n\
        @if\n\
        * go ->\n\
        * x [if ]\n\
        ->\n\
        [broken\n\
        SAM: bad \\q escape\n\
        []\n\
        -> a\n\
        -> b\n\
        @if x\n\
        @if y\n\
        @do\n\
        tail \\\n\
        [x\\u{110000}]\n\
        A: \\u{}\n\
        [y]\n\
        B: \\u12\n\
        * c -> \\u{12345678}\n\
        @tags ok, \\q\n\
        // note \\x\n";
    let errors = dlg::parse_script(text).unwrap_err();
    let lines: Vec<usize> = errors.iter().map(|e| e.line).collect();
    assert_eq!(lines, vec![1, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14, 16, 17, 18, 19, 20, 22, 23, 24, 25]);
    let message = |line: usize| errors.iter().find(|e| e.line == line).map(|e| e.message.as_str()).unwrap_or("");
    assert_eq!(message(1), "expected an `[id]` line before the first entry");
    assert_eq!(message(4), "this entry already has a line; start a new entry with `[id]`");
    assert!(message(5).starts_with("unknown directive `@when`"));
    assert_eq!(message(6), "`@if` needs a condition");
    assert_eq!(message(7), "`->` needs the id of an entry");
    assert_eq!(message(8), "`[if ]` needs a condition");
    assert_eq!(message(9), "`->` needs the id of an entry");
    assert!(message(10).starts_with("an id line must end with `]`"));
    assert!(message(11).starts_with("unknown escape `\\q`"));
    assert!(message(12).starts_with("empty id"));
    assert_eq!(message(14), "this entry already has a `->` line");
    assert_eq!(message(16), "this entry already has an `@if` condition");
    assert!(message(17).starts_with("`@do` needs an effect"));
    assert!(message(18).starts_with("a line cannot end with `\\`"));
    assert_eq!(message(19), "`\\u{110000}` is not a character");
    assert!(message(22).starts_with("expected `{` after `\\u`"));
    assert!(message(23).contains("1 to 6 hexadecimal digits"));
    assert_eq!(errors[1].to_string(), "line 4: this entry already has a line; start a new entry with `[id]`");
    assert_eq!(errors[1], ScriptError { line: 4, message: "this entry already has a line; start a new entry with `[id]`".into() });

    // Text before the first entry is reported once, comments there are fine.
    let errors = dlg::parse_script("// fine\nstray\nstray again\n[a]\nA: ok\n").unwrap_err();
    assert_eq!(errors.iter().map(|e| e.line).collect::<Vec<_>>(), vec![2]);
    // Duplicate ids and dangling targets are for `validate_graph`, not for the parser.
    assert_eq!(dlg::parse_script("[a]\n-> nowhere\n[a]\n").map(|entries| entries.len()), Ok(2));
}

#[test]
fn parser_never_panics_on_garbage() {
    let mut rng = XorShift(0xFEED_FACE_CAFE_BEEF);
    const PIECES: &[&str] = &[
        "[", "]", "[a]", "*", "->", "//", "@if", "@do", "@tags", "@", ":", "\\", "\\u{", "}", "[if ", "[if", " ", "\n", "\r", "\t", "x", "\u{e9}",
        "\u{1F600}", ",", "\\e", "\\s", "-", ">", "\u{feff}", "\u{2028}",
    ];
    for _ in 0..3000 {
        let text: String = (0..rng.below(40)).map(|_| PIECES[rng.below(PIECES.len())]).collect();
        match dlg::parse_script(&text) {
            // Whatever parses can be written and read again.
            Ok(entries) => round_trip(&entries),
            Err(errors) => {
                assert!(!errors.is_empty());
                let line_count = text.split(['\n', '\r']).count();
                assert!(errors.iter().all(|e| e.line >= 1 && e.line <= line_count && !e.message.is_empty()));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Exports
// ---------------------------------------------------------------------------

fn export_doc() -> CodexDoc {
    let mut doc = CodexDoc::new("Harbor");
    doc.add_table("weapons", vec!["id".into(), "damage".into()]);
    doc.dialogues = vec![
        DialogueEntry { choices: vec![choice("A friend.", Some("d2"), None), choice("No one, \"sir\".", None, None)], ..entry("d1", "CAPTAIN", "Who goes there?") },
        entry("d2", "", "Fog, thick\nand cold."),
        entry("d3", "CAPTAIN", "Move  along."),
    ];
    doc
}

#[test]
fn localisation_table_lists_lines_and_choices() {
    let mut doc = export_doc();
    let row = |key: &str, id: &str, speaker: &str, choice_index: Option<usize>, text: &str| LocalisationRow {
        key: key.into(),
        entry_id: id.into(),
        speaker: speaker.into(),
        choice_index,
        text: text.into(),
    };
    let rows = dlg::localisation_rows(&doc);
    assert_eq!(
        rows,
        vec![
            row("d1.line", "d1", "CAPTAIN", None, "Who goes there?"),
            row("d1.choice.0", "d1", "CAPTAIN", Some(0), "A friend."),
            row("d1.choice.1", "d1", "CAPTAIN", Some(1), "No one, \"sir\"."),
            row("d2.line", "d2", "", None, "Fog, thick\nand cold."),
            row("d3.line", "d3", "CAPTAIN", None, "Move  along."),
        ]
    );
    assert_eq!(dlg::LOCALISATION_COLUMNS, ["key", "id", "speaker", "kind", "text"]);
    assert_eq!(rows[2].cells(), ["d1.choice.1", "d1", "CAPTAIN", "choice", "No one, \"sir\"."].map(str::to_owned));
    assert_eq!(
        serde_json::to_value(rows[0].to_record()).unwrap(),
        json!({ "key": "d1.line", "id": "d1", "speaker": "CAPTAIN", "kind": "line", "text": "Who goes there?" })
    );
    assert_eq!(
        dlg::localisation_csv(&doc),
        "key,id,speaker,kind,text\n\
         d1.line,d1,CAPTAIN,line,Who goes there?\n\
         d1.choice.0,d1,CAPTAIN,choice,A friend.\n\
         d1.choice.1,d1,CAPTAIN,choice,\"No one, \"\"sir\"\".\"\n\
         d2.line,d2,,line,\"Fog, thick\nand cold.\"\n\
         d3.line,d3,CAPTAIN,line,Move  along.\n"
    );
    assert_eq!(dlg::localisation_csv(&CodexDoc::new("empty")), "key,id,speaker,kind,text\n");

    // As a table of the document, for the spreadsheet engine.
    let index = dlg::write_localisation_table(&mut doc);
    assert_eq!(index, 1);
    assert_eq!(doc.tables.len(), 2);
    assert_eq!(doc.tables[0].name, "weapons");
    assert_eq!(doc.tables[1].name, dlg::LOCALISATION_TABLE);
    assert_eq!(doc.tables[1].columns, strings(&["key", "id", "speaker", "kind", "text"]));
    assert_eq!(doc.tables[1].rows, rows.iter().map(LocalisationRow::to_record).collect::<Vec<_>>());
    assert!(doc.tables[1].to_csv().starts_with("key,id,speaker,kind,text"));

    // Refreshing replaces the rows in place instead of adding a second table.
    doc.dialogues.truncate(1);
    doc.dialogues[0].line = "Halt!".into();
    assert_eq!(dlg::write_localisation_table(&mut doc), 1);
    assert_eq!(doc.tables.len(), 2);
    assert_eq!(doc.tables[1].rows.len(), 3);
    assert_eq!(doc.tables[1].rows[0]["text"], json!("Halt!"));
}

#[test]
fn statistics_count_entries_words_and_speakers() {
    assert_eq!(
        dlg::statistics(&export_doc()),
        DialogueStats {
            entries: 3,
            branching_entries: 1,
            choices: 2,
            words: 9,
            choice_words: 5,
            speakers: vec![
                SpeakerStats { speaker: "CAPTAIN".into(), lines: 2, words: 5 },
                SpeakerStats { speaker: String::new(), lines: 1, words: 4 },
            ],
        }
    );
    assert_eq!(dlg::statistics(&CodexDoc::new("empty")), DialogueStats::default());
    // Equal line counts are ordered by name.
    let doc = doc_of(vec![entry("1", "Zed", "a b c"), entry("2", "Amy", "a"), entry("3", "Bob", "")]);
    let names: Vec<(String, usize, usize)> = dlg::statistics(&doc).speakers.into_iter().map(|s| (s.speaker, s.lines, s.words)).collect();
    assert_eq!(names, vec![("Amy".to_owned(), 1, 1), ("Bob".to_owned(), 1, 0), ("Zed".to_owned(), 1, 3)]);
}

#[test]
fn compile_codex_carries_the_whole_dialogue_model() {
    let mut doc = CodexDoc::new("Harbor");
    doc.add_table("weapons", vec!["id".into(), "damage".into()]);
    doc.dialogues = vec![
        DialogueEntry {
            effects: strings(&["met = 1", "broken effect"]),
            tags: strings(&["start"]),
            notes: "secret note".into(),
            choices: vec![choice("A friend.", Some("d2"), None), choice("Gold!", Some("zz"), Some("gold >= 10"))],
            ..entry("d1", "CAPTAIN", "Who goes there?")
        },
        DialogueEntry { condition: Some("met".into()), ..entry("d2", "", "Fog.") },
    ];
    let compiled = compile_codex(&doc);
    assert_eq!(compiled["schema"], "gravora.codex.v1");
    assert_eq!(compiled["title"], "Harbor");
    assert!(compiled["tables"].is_array());
    let expected_dialogues = json!([
        {
            "id": "d1",
            "speaker": "CAPTAIN",
            "line": "Who goes there?",
            "next_id": null,
            "choices": [
                { "text": "A friend.", "next_id": "d2", "condition": null },
                { "text": "Gold!", "next_id": "zz", "condition": "gold >= 10" },
            ],
            "condition": null,
            "effects": ["met = 1", "broken effect"],
            "effect_ops": [{ "name": "met", "op": "=", "expr": "1" }],
            "tags": ["start"],
        },
        {
            "id": "d2",
            "speaker": "",
            "line": "Fog.",
            "next_id": null,
            "choices": [],
            "condition": "met",
            "effects": [],
            "effect_ops": [],
            "tags": [],
        },
    ]);
    assert_eq!(compiled["dialogues"], expected_dialogues);
    assert_eq!(dlg::compile_dialogues(&doc), expected_dialogues);
    assert!(!compiled.to_string().contains("secret note"));

    let errors = strings(&[
        "dialogue `d1` has invalid effect `broken effect`: expected `=`, `+=`, `-=`, `*=` or `/=` after `broken`",
        "dialogue `d1` choice 2 references missing target `zz`",
    ]);
    assert_eq!(compiled["validation_issues"], json!(errors));
    assert_eq!(validate_dialogues(&doc), errors);
    assert_eq!(
        compiled["dialogue_issues"],
        json!([
            { "severity": "error", "code": "bad-effect", "entry_index": 0, "entry_id": "d1", "choice_index": null, "message": errors[0] },
            { "severity": "error", "code": "broken-choice-target", "entry_index": 0, "entry_id": "d1", "choice_index": 1, "message": errors[1] },
            {
                "severity": "info",
                "code": "unset-variable",
                "entry_index": 0,
                "entry_id": "d1",
                "choice_index": null,
                "message": "variable `gold` is read by dialogue `d1` but never set by an effect",
            },
        ])
    );
    assert_eq!(compiled["dialogue_variables"], json!({ "reads": ["gold", "met"], "writes": ["met"] }));
    assert_eq!(dlg::compile_variables(&doc), json!({ "reads": ["gold", "met"], "writes": ["met"] }));

    // A document from before the dialogue engine compiles with the fields it always had.
    let mut old = CodexDoc::new("Story");
    old.add_dialogue("d1", "NPC", "Hello", Some("d2".into()));
    old.add_dialogue("d2", "NPC", "Bye", None);
    let compiled = compile_codex(&old);
    assert_eq!(compiled["dialogues"][0]["id"], "d1");
    assert_eq!(compiled["dialogues"][0]["speaker"], "NPC");
    assert_eq!(compiled["dialogues"][0]["line"], "Hello");
    assert_eq!(compiled["dialogues"][0]["next_id"], "d2");
    assert_eq!(compiled["dialogues"][1]["next_id"], json!(null));
    assert_eq!(compiled["validation_issues"], json!([]));
    assert_eq!(compiled["dialogue_issues"], json!([]));
}

// ---------------------------------------------------------------------------
// Odds and ends the editor relies on
// ---------------------------------------------------------------------------

#[test]
fn script_narration_forms() {
    // Without a colon the line is narration; with a colon of its own it may contain anything.
    let entries = dlg::parse_script("[a]\nThe fog rolls in.\n[b]\n: He said: go.\n[c]\n: * * *\n[d]\n:\n[e]\nHe said\\: go.\n").unwrap();
    assert_eq!(
        entries,
        vec![entry("a", "", "The fog rolls in."), entry("b", "", "He said: go."), entry("c", "", "* * *"), entry("d", "", ""), entry("e", "", "He said: go.")]
    );
    // An entry with neither speaker nor line writes no line at all, so `[d]` loses its bare colon.
    assert_eq!(dlg::entries_to_script(&entries), "[a]\n: The fog rolls in.\n\n[b]\n: He said: go.\n\n[c]\n: * * *\n\n[d]\n\n[e]\n: He said: go.\n");
}

#[test]
fn errors_and_states_have_readable_messages() {
    assert_eq!(EditError::EntryOutOfRange(4).to_string(), "there is no dialogue entry 4");
    assert_eq!(EditError::ChoiceOutOfRange { entry: 1, choice: 2 }.to_string(), "dialogue entry 1 has no choice 2");
    assert_eq!(EditError::EmptyId.to_string(), "a dialogue id cannot be empty");
    assert_eq!(EditError::DuplicateId("d1".into()).to_string(), "another dialogue entry already has id `d1`");
    assert_eq!(EditError::AmbiguousTarget("d1".into()).to_string(), "id `d1` belongs to an earlier entry too");
    assert_eq!(EditError::EntryHasChoices(3).to_string(), "dialogue entry 3 has choices, so it has no next link");
    assert_eq!(RunError::UnknownEntry("x".into()).to_string(), "no dialogue entry has id `x`");
    assert_eq!(RunError::ChoiceUnavailable(2).to_string(), "choice 2 is not available");
    assert_eq!(dlg::parse_effect("gold == 3").unwrap_err().to_string(), "`==` compares; write `gold = value` to assign");
    assert_eq!(dlg::parse_effect("").unwrap_err().to_string(), "empty effect");

    // Errors sort before warnings before hints.
    let mut severities = vec![Severity::Info, Severity::Error, Severity::Warning];
    severities.sort();
    assert_eq!(severities, vec![Severity::Error, Severity::Warning, Severity::Info]);
    assert_eq!(serde_json::to_value(severities).unwrap(), json!(["error", "warning", "info"]));
}

#[test]
fn runner_copies_give_a_step_back() {
    let doc = gate_doc();
    let mut run = DialogueRunner::start(&doc, "gate", BTreeMap::new()).unwrap();
    run.advance().unwrap();
    let checkpoint = run.clone();
    run.choose(0).unwrap();
    assert_eq!(run.vars().get("gold"), Some(&2.0));
    // The copy is untouched and can take the other branch.
    let mut run = checkpoint;
    assert_eq!(run.vars().get("gold"), Some(&12.0));
    assert_eq!(run.transcript().len(), 2);
    assert_eq!(run.choose(2), Ok(RunState::Finished));
}
