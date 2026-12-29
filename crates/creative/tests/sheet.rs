//! Tests of `creative::sheet`, the spreadsheet engine of Tablen Codex.

use std::collections::BTreeMap;

use creative::bridge::{CodexDoc, CodexTable};
use creative::sheet::*;
use serde_json::{Value, json};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn table(name: &str, columns: &[&str], rows: &[Vec<Value>]) -> CodexTable {
    CodexTable {
        name: name.into(),
        columns: columns.iter().map(|c| c.to_string()).collect(),
        rows: rows
            .iter()
            .map(|row| {
                let mut map = BTreeMap::new();
                for (c, v) in columns.iter().zip(row.iter()) {
                    if !v.is_null() {
                        map.insert(c.to_string(), v.clone());
                    }
                }
                map
            })
            .collect(),
    }
}

fn doc(tables: Vec<CodexTable>) -> CodexDoc {
    let mut d = CodexDoc::new("test");
    d.tables = tables;
    d
}

/// Value of one formula alone in a one-cell table.
fn calc(formula: &str) -> CellValue {
    let d = doc(vec![table("t", &["f"], &[vec![json!(formula)]])]);
    evaluate(&d).value(0, 0, 0).clone()
}

/// Display text of one formula alone in a one-cell table.
fn show(formula: &str) -> String {
    format_value(&calc(formula))
}

/// Display texts of a whole evaluated table, row by row.
fn grid(ev: &EvaluatedDoc, t: usize) -> Vec<Vec<String>> {
    let table = &ev.tables[t];
    (0..table.row_count).map(|r| (0..table.col_count()).map(|c| table.text(r, c)).collect()).collect()
}

/// Display texts of one column of an evaluated table.
fn column(ev: &EvaluatedDoc, t: usize, name: &str) -> Vec<String> {
    let table = &ev.tables[t];
    let c = table.column_index(name).unwrap();
    (0..table.row_count).map(|r| table.text(r, c)).collect()
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

// ---------------------------------------------------------------------------
// Values and formatting
// ---------------------------------------------------------------------------

#[test]
fn numbers_are_formatted_without_float_noise() {
    let cases: [(f64, &str); 22] = [
        (0.0, "0"),
        (-0.0, "0"),
        (0.1 + 0.2, "0.3"),
        (0.3 - 0.1, "0.2"),
        (1.0 / 3.0, "0.333333333333333"),
        (2.0 / 3.0, "0.666666666666667"),
        (-2.0 / 3.0, "-0.666666666666667"),
        (100.0, "100"),
        (1234.5, "1234.5"),
        (-1234.5, "-1234.5"),
        (0.1, "0.1"),
        (123456789012345.0, "123456789012345"),
        (999999999999999.9, "1E+15"),
        (1e15, "1E+15"),
        (1e21, "1E+21"),
        (-2.5e20, "-2.5E+20"),
        (0.000000001, "0.000000001"),
        (1e-10, "1E-10"),
        (1.5e-12, "1.5E-12"),
        (-1e-20, "-1E-20"),
        (f64::MAX, "1.79769313486232E+308"),
        (4.35 * 100.0, "435"),
    ];
    for (n, expected) in cases {
        assert_eq!(format_number(n), expected, "{n:?}");
    }
    assert_eq!(format_number(f64::NAN), "#NUM!");
    assert_eq!(format_number(f64::INFINITY), "#NUM!");

    assert_eq!(format_fixed(1.0 / 3.0, 2), "0.33");
    assert_eq!(format_fixed(-0.001, 2), "0.00");
    assert_eq!(format_fixed(-1.5, 1), "-1.5");
    assert_eq!(format_fixed(12.0, 0), "12");
    assert_eq!(format_fixed(f64::NAN, 2), "#NUM!");

    assert_eq!(format_value(&CellValue::Empty), "");
    assert_eq!(format_value(&CellValue::Number(-0.0)), "0");
    assert_eq!(format_value(&CellValue::Text("a b".into())), "a b");
    assert_eq!(format_value(&CellValue::Bool(true)), "TRUE");
    assert_eq!(format_value(&CellValue::Bool(false)), "FALSE");
    assert_eq!(CellValue::number(-0.0), CellValue::Number(0.0));
    assert!(matches!(CellValue::number(-0.0), CellValue::Number(n) if n.is_sign_positive()));
    assert_eq!(CellValue::number(f64::NAN), CellValue::Error(CellError::Num));
}

#[test]
fn error_codes_round_trip() {
    let codes = ["#DIV/0!", "#REF!", "#NAME?", "#VALUE!", "#CYCLE!", "#NUM!", "#N/A", "#ERROR!"];
    assert_eq!(CellError::ALL.map(|e| e.code()), codes);
    for e in CellError::ALL {
        assert_eq!(CellError::from_code(e.code()), Some(e));
        assert_eq!(CellError::from_code(&e.code().to_lowercase()), Some(e));
        assert_eq!(format_value(&CellValue::Error(e)), e.code());
        assert_eq!(e.to_string(), e.code());
        // An error code is a literal of the formula language.
        assert_eq!(calc(&format!("={}", e.code())), CellValue::Error(e));
    }
    assert_eq!(CellError::from_code("#NOPE"), None);
}

#[test]
fn column_letters_and_a1_addresses() {
    let cases = [(0, "A"), (1, "B"), (25, "Z"), (26, "AA"), (27, "AB"), (51, "AZ"), (52, "BA"), (701, "ZZ"), (702, "AAA"), (18277, "ZZZ")];
    for (index, letters) in cases {
        assert_eq!(column_letters(index), letters);
        assert_eq!(column_index(letters), Some(index));
        assert_eq!(column_index(&letters.to_lowercase()), Some(index));
    }
    for i in 0..3000 {
        assert_eq!(column_index(&column_letters(i)), Some(i));
    }
    assert_eq!(column_index(""), None);
    assert_eq!(column_index("AAAA"), None);
    assert_eq!(column_index("A1"), None);

    assert_eq!(parse_a1("B2"), Some(CellAddr::new(1, 1)));
    assert_eq!(parse_a1("aa10"), Some(CellAddr::new(26, 9)));
    for bad in ["", "B", "2", "B0", "$B$2", "B2x", "ABCD1", "B12345678", "é1"] {
        assert_eq!(parse_a1(bad), None, "{bad}");
    }
    assert_eq!(CellAddr::new(1, 1).to_a1(), "B2");
    assert_eq!(CellAddr { col: 27, row: 0, abs_col: true, abs_row: false }.to_a1(), "$AB1");
    assert_eq!(CellAddr { col: 0, row: 9, abs_col: true, abs_row: true }.to_a1(), "$A$10");
}

// ---------------------------------------------------------------------------
// Formula language
// ---------------------------------------------------------------------------

#[test]
fn precedence_and_associativity_table() {
    let cases = [
        ("=1+2*3", "7"),
        ("=(1+2)*3", "9"),
        ("=2*3+4", "10"),
        ("=10-4-3", "3"),
        ("=10-(4-3)", "9"),
        ("=100/10/5", "2"),
        ("=100/(10/5)", "50"),
        ("=8/2*4", "16"),
        ("=7-2+1", "6"),
        ("=2^3^2", "512"),
        ("=(2^3)^2", "64"),
        ("=-2^2", "4"),
        ("=-(2^2)", "-4"),
        ("=0-2^2", "-4"),
        ("=1-2^2", "-3"),
        ("=2^-2", "0.25"),
        ("=-2^-2", "0.25"),
        ("=-2^3", "-8"),
        ("=2*3^2", "18"),
        ("=2^2*3", "12"),
        ("=--3", "3"),
        ("=-3-2", "-5"),
        ("=2*-3", "-6"),
        ("=10 - - 3", "13"),
        ("=+5", "5"),
        ("=2+3*4^2/8-1", "7"),
        ("=1+2&3+4", "37"),
        ("=2&3*2", "26"),
        ("=\"a\"&1+1", "a2"),
        ("=\"a\"&\"b\"=\"ab\"", "TRUE"),
        ("=1+1=2", "TRUE"),
        ("=1=2-1", "TRUE"),
        ("=3>2=FALSE", "FALSE"),
        ("=1<2=TRUE", "TRUE"),
        ("=2>1>0", "TRUE"),
        ("=1=1=1", "TRUE"),
        ("=1e3+1", "1001"),
        ("=.5*4", "2"),
        ("= 4 ^ .5", "2"),
        ("=5.", "5"),
        ("  = 3 * 4  ", "12"),
    ];
    for (formula, expected) in cases {
        assert_eq!(show(formula), expected, "{formula}");
    }

    let num = |n: f64| Box::new(Expr::Number(n));
    assert_eq!(parse_formula("-2^2").unwrap(), Expr::Binary(BinaryOp::Pow, Box::new(Expr::Unary(UnaryOp::Neg, num(2.0))), num(2.0)));
    assert_eq!(parse_formula("2^3^2").unwrap(), Expr::Binary(BinaryOp::Pow, num(2.0), Box::new(Expr::Binary(BinaryOp::Pow, num(3.0), num(2.0)))));
    assert_eq!(parse_formula("1-2-3").unwrap(), Expr::Binary(BinaryOp::Sub, Box::new(Expr::Binary(BinaryOp::Sub, num(1.0), num(2.0))), num(3.0)));
    assert_eq!(
        parse_formula("1+2*3").unwrap(),
        Expr::Binary(BinaryOp::Add, num(1.0), Box::new(Expr::Binary(BinaryOp::Mul, num(2.0), num(3.0))))
    );
    assert_eq!(
        parse_formula("=1<2&3").unwrap(),
        Expr::Binary(BinaryOp::Lt, num(1.0), Box::new(Expr::Binary(BinaryOp::Concat, num(2.0), num(3.0))))
    );
    assert_eq!(BinaryOp::Pow.level(), 5);
    assert_eq!(BinaryOp::Eq.level(), 1);
}

#[test]
fn literals_and_reference_forms_parse_to_the_documented_tree() {
    let reference = |table: Option<&str>, target: RefTarget| Expr::Ref(Reference { table: table.map(str::to_owned), target });
    let abs = CellAddr { col: 1, row: 1, abs_col: true, abs_row: true };
    let cases = [
        ("=12.5", Expr::Number(12.5)),
        ("=\"a \"\"b\"\"\"", Expr::Text("a \"b\"".into())),
        ("=true", Expr::Bool(true)),
        ("=False", Expr::Bool(false)),
        ("=#div/0!", Expr::Error(CellError::Div0)),
        ("=price", reference(None, RefTarget::Name("price".into()))),
        ("=força_2", reference(None, RefTarget::Name("força_2".into()))),
        ("=B2", reference(None, RefTarget::Name("B2".into()))),
        ("=$B$2", reference(None, RefTarget::Cell(abs))),
        ("=B$2", reference(None, RefTarget::Cell(CellAddr { abs_col: false, ..abs }))),
        ("=$B2", reference(None, RefTarget::Cell(CellAddr { abs_row: false, ..abs }))),
        ("=A1:B5", reference(None, RefTarget::Range(CellAddr::new(0, 0), CellAddr::new(1, 4)))),
        ("=$A$1:B5", reference(None, RefTarget::Range(CellAddr { col: 0, row: 0, abs_col: true, abs_row: true }, CellAddr::new(1, 4)))),
        ("=[price]", reference(None, RefTarget::Column("price".into()))),
        ("=[@unit price]", reference(None, RefTarget::ThisRow("unit price".into()))),
        ("=[a]]b]", reference(None, RefTarget::Column("a]b".into()))),
        ("=items!B2", reference(Some("items"), RefTarget::Cell(CellAddr::new(1, 1)))),
        ("=items!$B$2", reference(Some("items"), RefTarget::Cell(abs))),
        ("=items!A1:B5", reference(Some("items"), RefTarget::Range(CellAddr::new(0, 0), CellAddr::new(1, 4)))),
        ("=items![price]", reference(Some("items"), RefTarget::Column("price".into()))),
        ("=items![@price]", reference(Some("items"), RefTarget::ThisRow("price".into()))),
        ("='my items'!B2", reference(Some("my items"), RefTarget::Cell(CellAddr::new(1, 1)))),
        ("='o''brien'![x]", reference(Some("o'brien"), RefTarget::Column("x".into()))),
        ("=TRUE!A1", reference(Some("TRUE"), RefTarget::Cell(CellAddr::new(0, 0)))),
    ];
    for (text, expected) in cases {
        assert_eq!(parse_formula(text).unwrap(), expected, "{text}");
    }
    assert_eq!(
        parse_formula("=sum(1; x, \"a\")").unwrap(),
        Expr::Call("SUM".into(), vec![Expr::Number(1.0), reference(None, RefTarget::Name("x".into())), Expr::Text("a".into())])
    );
    assert_eq!(parse_formula("=now()").unwrap(), Expr::Call("NOW".into(), vec![]));
    // `!=` is the comparison, never a table qualifier.
    assert_eq!(
        parse_formula("=a!=b").unwrap(),
        Expr::Binary(BinaryOp::Ne, Box::new(reference(None, RefTarget::Name("a".into()))), Box::new(reference(None, RefTarget::Name("b".into()))))
    );
}

#[test]
fn formula_references_report_byte_spans() {
    let text = "= hp + items![max hp] * SUM($A$1:B2) & \"hp\" & 'my t'!C3";
    let spans = formula_references(text);
    let found: Vec<&str> = spans.iter().map(|s| &text[s.start..s.end]).collect();
    assert_eq!(found, ["hp", "items![max hp]", "$A$1:B2", "'my t'!C3"]);
    assert_eq!(spans[0].reference, Reference { table: None, target: RefTarget::Name("hp".into()) });
    assert_eq!(spans[3].reference, Reference { table: Some("my t".into()), target: RefTarget::Cell(CellAddr::new(2, 2)) });
    assert!(formula_references("=1+").is_empty());
    // Byte offsets, not characters.
    let text = "=\"é\" & força";
    let spans = formula_references(text);
    assert_eq!(&text[spans[0].start..spans[0].end], "força");
}

#[test]
fn syntax_errors_are_reported_with_a_position_and_never_panic() {
    let cases = [
        ("=", 1),
        ("", 0),
        ("=1+", 3),
        ("=(1", 3),
        ("=1)", 2),
        ("=1 2", 3),
        ("=SUM(1,", 7),
        ("=SUM(1 2)", 7),
        ("=\"abc", 1),
        ("=[price", 1),
        ("=[]", 1),
        ("=[@]", 1),
        ("=$", 1),
        ("=$B", 1),
        ("=items!", 7),
        ("=items!foo", 7),
        ("='x'", 4),
        ("='x", 1),
        ("=A1:", 4),
        ("=A1:foo", 4),
        ("=#BOGUS", 1),
        ("=1 @ 2", 3),
        ("=*2", 1),
        ("=1e999", 1),
    ];
    for (text, position) in cases {
        let err = parse_formula(text).unwrap_err();
        assert_eq!(err.position, position, "{text}: {err}");
        assert!(!err.message.is_empty());
        if !text.is_empty() {
            assert_eq!(calc(text), CellValue::Error(CellError::Syntax), "{text}");
        }
    }
    assert_eq!(parse_formula("=1+").unwrap_err().to_string(), "unexpected end of formula at position 3");
    assert_eq!(parse_formula("=1 2").unwrap_err().message, "unexpected `2`");
}

#[test]
fn nesting_and_length_limits_fail_cleanly() {
    let nested = |n: usize| format!("={}1{}", "(".repeat(n), ")".repeat(n));
    assert_eq!(show(&nested(MAX_FORMULA_NESTING)), "1");
    assert!(parse_formula(&nested(MAX_FORMULA_NESTING + 1)).is_err());
    assert!(parse_formula(&format!("={}1", "-".repeat(MAX_FORMULA_NESTING + 1))).is_err());
    assert_eq!(show(&format!("={}1", "-".repeat(MAX_FORMULA_NESTING))), "1");
    assert!(parse_formula(&format!("=2{}", "^1".repeat(MAX_FORMULA_NESTING + 1))).is_err());
    assert!(parse_formula(&format!("={}1{}", "ABS(".repeat(MAX_FORMULA_NESTING + 1), ")".repeat(MAX_FORMULA_NESTING + 1))).is_err());

    let chain = |ops: usize| format!("=1{}", "+1".repeat(ops));
    assert_eq!(show(&chain(MAX_FORMULA_DEPTH - 1)), MAX_FORMULA_DEPTH.to_string());
    assert_eq!(calc(&chain(MAX_FORMULA_DEPTH)), CellValue::Error(CellError::Syntax));

    // Far beyond the limits: an error, not a stack overflow.
    assert!(parse_formula(&nested(3000)).is_err());
    assert!(parse_formula(&format!("={}", "1+".repeat(MAX_FORMULA_BYTES))).is_err());
    let long = format!("=\"{}\"", "x".repeat(MAX_FORMULA_BYTES));
    assert_eq!(parse_formula(&long).unwrap_err().position, 0);
}

fn random_reference(rng: &mut Rng) -> Reference {
    let names = ["hp", "max_hp", "B2", "lv1", "força"];
    let any_names = ["hp", "max hp", "B2", "a]b", "it's", "true", "1st", "ção", "@at", "'q"];
    let tables = ["items", "my table", "o'brien", "TRUE", "t2"];
    let table = if rng.below(2) == 0 { None } else { Some(rng.pick(&tables).to_string()) };
    let addr = |rng: &mut Rng| CellAddr { col: rng.below(800), row: rng.below(5000), abs_col: rng.below(2) == 0, abs_row: rng.below(2) == 0 };
    let target = match rng.below(5) {
        0 if table.is_none() => RefTarget::Name(rng.pick(&names).to_string()),
        0 | 1 => RefTarget::ThisRow(rng.pick(&any_names).to_string()),
        2 => RefTarget::Column(rng.pick(&any_names).to_string()),
        3 => {
            let mut a = addr(rng);
            if table.is_none() && !a.abs_col && !a.abs_row {
                a.abs_row = true;
            }
            RefTarget::Cell(a)
        }
        _ => RefTarget::Range(addr(rng), addr(rng)),
    };
    Reference { table, target }
}

fn random_expr(rng: &mut Rng, depth: usize) -> Expr {
    let numbers = [0.0, 1.0, 2.0, 42.0, 0.5, 0.1, 1234.5678, 1e21, 1.5e-7, 3e300];
    let texts = ["", "a", "say \"hi\"", "a,b;c", "hp", "=1+1", "line\nbreak", "é"];
    let ops = [
        BinaryOp::Add,
        BinaryOp::Sub,
        BinaryOp::Mul,
        BinaryOp::Div,
        BinaryOp::Pow,
        BinaryOp::Concat,
        BinaryOp::Eq,
        BinaryOp::Ne,
        BinaryOp::Lt,
        BinaryOp::Le,
        BinaryOp::Gt,
        BinaryOp::Ge,
    ];
    let leaf = depth == 0 || rng.below(4) == 0;
    if leaf {
        return match rng.below(5) {
            0 => Expr::Number(*rng.pick(&numbers)),
            1 => Expr::Text(rng.pick(&texts).to_string()),
            2 => Expr::Bool(rng.below(2) == 0),
            3 => Expr::Error(*rng.pick(&CellError::ALL)),
            _ => Expr::Ref(random_reference(rng)),
        };
    }
    match rng.below(4) {
        0 => Expr::Unary(if rng.below(2) == 0 { UnaryOp::Neg } else { UnaryOp::Plus }, Box::new(random_expr(rng, depth - 1))),
        1 | 2 => Expr::Binary(*rng.pick(&ops), Box::new(random_expr(rng, depth - 1)), Box::new(random_expr(rng, depth - 1))),
        _ => {
            let name = rng.pick(&FUNCTION_NAMES).to_string();
            let count = rng.below(4);
            Expr::Call(name, (0..count).map(|_| random_expr(rng, depth - 1)).collect())
        }
    }
}

#[test]
fn printing_then_parsing_gives_the_same_tree() {
    let mut rng = Rng(0x9E3779B97F4A7C15);
    for i in 0..3000 {
        let expr = random_expr(&mut rng, 5);
        let text = format_expr(&expr);
        let parsed = parse_formula(&text);
        assert_eq!(parsed.as_ref(), Ok(&expr), "case {i}: {text}");
        assert_eq!(parse_formula(&format!("={text}")), Ok(expr.clone()));
        assert_eq!(expr.to_string(), text);
        // The canonical text is a fixed point.
        assert_eq!(format_expr(&parsed.unwrap()), text);
    }
    // Minimal parentheses, canonical spelling.
    let cases = [
        ("=((1+2))*3", "(1 + 2) * 3"),
        ("=1+(2*3)", "1 + 2 * 3"),
        ("=1-(2-3)", "1 - (2 - 3)"),
        ("=(1-2)-3", "1 - 2 - 3"),
        ("=-(2^2)", "-(2^2)"),
        ("=(-2)^2", "-2^2"),
        ("=2^(3^2)", "2^3^2"),
        ("=(2^3)^2", "(2^3)^2"),
        ("=sum( a ;b )", "SUM(a, b)"),
        ("=a!=b", "a <> b"),
        ("=a==b", "a = b"),
        ("=items ! [ price ]", "items![ price ]"),
        ("='items'!b2", "items!B2"),
        ("=[@hp]", "[@hp]"),
        ("=$b$2:c3", "$B$2:C3"),
        ("=1.50", "1.5"),
        ("=\"a\"&true", "\"a\" & TRUE"),
    ];
    for (source, canonical) in cases {
        assert_eq!(format_expr(&parse_formula(source).unwrap()), canonical, "{source}");
    }
}

#[test]
fn random_text_never_panics_the_parser_or_the_evaluator() {
    let alphabet: Vec<char> = "0123456789.eE+-*/^&()[]@!$:,;=<>\"'# \tABZabz_hpx%é\n".chars().collect();
    let mut rng = Rng(0xDEADBEEFCAFEF00D);
    let mut rows = Vec::new();
    let mut parsed = 0;
    for _ in 0..4000 {
        let len = rng.below(24);
        let text: String = std::iter::once('=').chain((0..len).map(|_| *rng.pick(&alphabet))).collect();
        if let Ok(expr) = parse_formula(&text) {
            parsed += 1;
            assert_eq!(parse_formula(&format_expr(&expr)), Ok(expr), "{text:?}");
        }
        let _ = formula_references(&text);
        rows.push(vec![json!(text), json!(rng.below(10)), json!("hp")]);
    }
    assert!(parsed > 20, "only {parsed} random formulas parsed");
    let d = doc(vec![table("t", &["a", "b", "hp"], &rows), table("x", &["a"], &[vec![json!("=t!A1")]])]);
    let ev = evaluate(&d);
    assert_eq!(ev.tables[0].row_count, 4000);
    for row in 0..4000 {
        if let CellValue::Number(n) = ev.value(0, row, 0) {
            assert!(n.is_finite());
        }
    }
}

// ---------------------------------------------------------------------------
// Functions
// ---------------------------------------------------------------------------

#[test]
fn every_function_with_exact_results() {
    let cases = [
        // Aggregates over values written directly.
        ("=SUM(1,2,3,4)", "10"),
        ("=SUM()", "0"),
        ("=SUM(0.1,0.2)", "0.3"),
        ("=SUM(TRUE, 2)", "3"),
        ("=SUM(1, \"7\")", "8"),
        ("=SUM(1, \"x\")", "#VALUE!"),
        ("=AVG(10,20,30)", "20"),
        ("=AVERAGE(1,2)", "1.5"),
        ("=MIN(3,1,2)", "1"),
        ("=MAX(3,1,2)", "3"),
        ("=MIN(-1)", "-1"),
        ("=COUNT(1, \"a\", \"2\", TRUE)", "3"),
        ("=COUNT(1/0, 5)", "1"),
        ("=COUNTA(1, \"a\", \"\")", "3"),
        ("=MEDIAN(5,1,3)", "3"),
        ("=MEDIAN(4,1,3,2)", "2.5"),
        ("=MEDIAN(7)", "7"),
        // Logic.
        ("=IF(1>0, \"y\", \"n\")", "y"),
        ("=IF(0, \"y\", \"n\")", "n"),
        ("=IF(FALSE, 1)", "FALSE"),
        ("=IF(\"true\", 1, 2)", "1"),
        ("=IF(\"abc\", 1, 2)", "#VALUE!"),
        ("=IF(TRUE, 1, 1/0)", "1"),
        ("=IF(FALSE, 1/0, 2)", "2"),
        ("=IF(1/0, 1, 2)", "#DIV/0!"),
        ("=IFERROR(1/0, \"x\")", "x"),
        ("=IFERROR(5, \"x\")", "5"),
        ("=IFERROR(nosuch, 0)", "0"),
        ("=IFERROR(1/0, 2/0)", "#DIV/0!"),
        ("=AND(TRUE, 1, 2>1)", "TRUE"),
        ("=AND(TRUE, FALSE)", "FALSE"),
        ("=AND(FALSE, 1/0)", "FALSE"),
        ("=AND(1/0, FALSE)", "#DIV/0!"),
        ("=OR(FALSE, 0)", "FALSE"),
        ("=OR(FALSE, 3)", "TRUE"),
        ("=OR(TRUE, 1/0)", "TRUE"),
        ("=OR(\"x\")", "#VALUE!"),
        ("=NOT(TRUE)", "FALSE"),
        ("=NOT(0)", "TRUE"),
        ("=NOT(1/0)", "#DIV/0!"),
        // Math.
        ("=ABS(-3)", "3"),
        ("=ABS(3)", "3"),
        ("=SIGN(-2)", "-1"),
        ("=SIGN(0)", "0"),
        ("=SIGN(5)", "1"),
        ("=ROUND(2.5)", "3"),
        ("=ROUND(-2.5)", "-3"),
        ("=ROUND(2.4)", "2"),
        ("=ROUND(1.005, 2)", "1.01"),
        ("=ROUND(2.675, 2)", "2.68"),
        ("=ROUND(-1.005, 2)", "-1.01"),
        ("=ROUND(1234.5678, -2)", "1200"),
        ("=ROUND(1250, -2)", "1300"),
        ("=ROUND(0.1+0.2, 1)", "0.3"),
        ("=ROUND(1.23456, 3)", "1.235"),
        ("=ROUND(5, 400)", "5"),
        ("=ROUND(5, -400)", "0"),
        ("=TRUNC(2.9)", "2"),
        ("=TRUNC(-2.9)", "-2"),
        ("=TRUNC(2.37, 1)", "2.3"),
        ("=TRUNC(2.3, 1)", "2.3"),
        ("=TRUNC(1299, -2)", "1200"),
        ("=FLOOR(2.7)", "2"),
        ("=FLOOR(-2.1)", "-3"),
        ("=CEIL(2.1)", "3"),
        ("=CEIL(-2.7)", "-2"),
        ("=MOD(7, 3)", "1"),
        ("=MOD(-1, 3)", "2"),
        ("=MOD(1, -3)", "-2"),
        ("=MOD(5.5, 2)", "1.5"),
        ("=MOD(1, 0)", "#DIV/0!"),
        ("=SQRT(16)", "4"),
        ("=SQRT(2)", "1.4142135623731"),
        ("=SQRT(-1)", "#NUM!"),
        ("=POW(2, 10)", "1024"),
        ("=POW(0, -1)", "#DIV/0!"),
        ("=EXP(0)", "1"),
        ("=EXP(1)", "2.71828182845905"),
        ("=LN(1)", "0"),
        ("=LN(EXP(2))", "2"),
        ("=LN(0)", "#NUM!"),
        ("=LOG10(1000)", "3"),
        ("=LOG10(0.01)", "-2"),
        ("=LOG10(-1)", "#NUM!"),
        ("=CLAMP(15, 0, 10)", "10"),
        ("=CLAMP(-5, 0, 10)", "0"),
        ("=CLAMP(5, 10, 0)", "5"),
        ("=CLAMP(50, 10, 0)", "10"),
        ("=LERP(0, 100, 0.25)", "25"),
        ("=LERP(10, 20, 2)", "30"),
        // Text.
        ("=CONCAT(\"a\", 1, TRUE)", "a1TRUE"),
        ("=CONCAT()", ""),
        ("=CONCAT(0.1+0.2, \"|\", 1/4)", "0.3|0.25"),
        ("=LEN(\"héllo\")", "5"),
        ("=LEN(12345)", "5"),
        ("=LEN(\"\")", "0"),
        ("=UPPER(\"abc é\")", "ABC É"),
        ("=LOWER(\"ÀBC\")", "àbc"),
        ("=UPPER(1/0)", "#DIV/0!"),
        // Names ignore case, `;` separates arguments too.
        ("=sum(1,2)", "3"),
        ("=Sum(1;2)", "3"),
        ("=rOuNd(2.345; 1)", "2.3"),
        // Unknown names and wrong argument counts.
        ("=FOO(1)", "#NAME?"),
        ("=ABS()", "#VALUE!"),
        ("=ABS(1, 2)", "#VALUE!"),
        ("=IF(1)", "#VALUE!"),
        ("=IF(1,2,3,4)", "#VALUE!"),
        ("=MIN()", "#VALUE!"),
        ("=MEDIAN()", "#VALUE!"),
        ("=COUNT()", "#VALUE!"),
        ("=AND()", "#VALUE!"),
        ("=NOT()", "#VALUE!"),
        ("=ROUND()", "#VALUE!"),
        ("=ROUND(1,2,3)", "#VALUE!"),
        ("=MOD(1)", "#VALUE!"),
        ("=CLAMP(1,2)", "#VALUE!"),
        ("=LEN()", "#VALUE!"),
        ("=LOOKUP(1,2)", "#VALUE!"),
        ("=SUMIF(1)", "#VALUE!"),
        ("=COUNTIF(1, 1)", "#VALUE!"),
    ];
    for (formula, expected) in cases {
        assert_eq!(show(formula), expected, "{formula}");
    }
    assert_eq!(calc("=LEN(\"abc\")"), CellValue::Number(3.0));
    assert_eq!(calc("=1=1"), CellValue::Bool(true));
    assert_eq!(calc("=\"\""), CellValue::Text(String::new()));
}

#[test]
fn function_list_is_sorted_and_every_name_is_implemented() {
    let mut sorted = FUNCTION_NAMES.to_vec();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted, FUNCTION_NAMES);
    for name in FUNCTION_NAMES {
        assert_ne!(calc(&format!("={name}(1)")), CellValue::Error(CellError::Name), "{name}");
        assert_ne!(calc(&format!("={}(1, 2, 3)", name.to_lowercase())), CellValue::Error(CellError::Name), "{name}");
    }
    for required in [
        "SUM", "AVG", "MIN", "MAX", "CLAMP", "LERP", "ROUND", "FLOOR", "CEIL", "ABS", "IF", "COUNT", "COUNTA", "SUMIF", "COUNTIF", "AVERAGEIF", "AND", "OR", "NOT",
        "MOD", "SQRT", "POW", "EXP", "LN", "LOG10", "SIGN", "TRUNC", "MEDIAN", "CONCAT", "LEN", "UPPER", "LOWER", "LOOKUP",
    ] {
        assert!(FUNCTION_NAMES.contains(&required), "{required}");
    }
}

#[test]
fn aggregates_over_ranges_skip_text_booleans_and_empty_cells() {
    let d = doc(vec![
        table("t", &["v"], &[vec![json!(1)], vec![json!("x")], vec![json!(true)], vec![Value::Null], vec![json!(2.5)], vec![json!("7")]]),
        table(
            "out",
            &["f"],
            &[
                vec![json!("=SUM(t![v])")],
                vec![json!("=COUNT(t![v])")],
                vec![json!("=COUNTA(t![v])")],
                vec![json!("=AVERAGE(t![v])")],
                vec![json!("=MIN(t![v])")],
                vec![json!("=MAX(t![v])")],
                vec![json!("=MEDIAN(t![v])")],
                vec![json!("=SUM(t!A1:A6, 10, t!A5)")],
                vec![json!("=SUM(t!A2:A4)")],
                vec![json!("=MIN(t!A2:A4)")],
                vec![json!("=AVERAGE(t!A2:A4)")],
                vec![json!("=MEDIAN(t!A2:A4)")],
                vec![json!("=COUNT(t!A2:A4)")],
                vec![json!("=CONCAT(t!A1:A3)")],
                vec![json!("=AND(t!A1:A3)")],
                vec![json!("=OR(t!A2:A2)")],
                vec![json!("=t!A6 * 2")],
                vec![json!("=t!A2 * 2")],
                vec![json!("=SUM(t!A6)")],
            ],
        ),
    ]);
    let ev = evaluate(&d);
    assert_eq!(
        column(&ev, 1, "f"),
        ["3.5", "2", "5", "1.75", "1", "2.5", "1.75", "16", "0", "0", "#DIV/0!", "#NUM!", "0", "1xTRUE", "TRUE", "#VALUE!", "14", "#VALUE!", "0"]
    );
}

#[test]
fn conditional_aggregates_and_criteria() {
    let units = table(
        "units",
        &["class", "hp", "lvl", "share"],
        &[
            vec![json!("tank"), json!(100), json!(1), json!("=hp / SUMIF([class], class, [hp])")],
            vec![json!("dps"), json!(40), json!(5), json!("=hp / SUMIF([class], class, [hp])")],
            vec![json!("Tank"), json!(120), json!(10), json!("=hp / SUMIF([class], class, [hp])")],
            vec![json!("healer"), json!(30), json!(3), json!("=COUNTIF([class], class)")],
            vec![json!("dps"), json!(50), Value::Null, json!("=AVERAGEIF([class], [@class], [hp])")],
        ],
    );
    let cases = [
        ("=COUNTIF(units![class], \"tank\")", "2"),
        ("=COUNTIF(units![class], \"TANK\")", "2"),
        ("=SUMIF(units![class], \"tank\", units![hp])", "220"),
        ("=AVERAGEIF(units![class], \"dps\", units![hp])", "45"),
        ("=AVERAGEIF(units![class], \"none\", units![hp])", "#DIV/0!"),
        ("=SUMIF(units![hp], \">=50\")", "270"),
        ("=SUMIF(units![hp], \"<50\")", "70"),
        ("=SUMIF(units![hp], \"<=40\")", "70"),
        ("=SUMIF(units![hp], 40)", "40"),
        ("=SUMIF(units![hp], \"=40\")", "40"),
        ("=SUMIF(units![hp], \"<>40\")", "300"),
        ("=COUNTIF(units![hp], \">40\")", "3"),
        ("=AVERAGEIF(units![hp], \">40\")", "90"),
        ("=COUNTIF(units![class], \"<>dps\")", "3"),
        ("=COUNTIF(units![class], \"*a*\")", "3"),
        ("=COUNTIF(units![class], \"d?s\")", "2"),
        ("=COUNTIF(units![class], \"<>*a*\")", "2"),
        ("=COUNTIF(units![class], \"t*k\")", "2"),
        ("=COUNTIF(units![class], \"~*\")", "0"),
        ("=COUNTIF(units![class], \">healer\")", "2"),
        ("=COUNTIF(units![lvl], \"\")", "1"),
        ("=COUNTIF(units![lvl], \"<>\")", "4"),
        ("=COUNTIF(units![lvl], \">2\")", "3"),
        ("=COUNTIF(units!A1:C5, \"dps\")", "2"),
        ("=SUMIF(units![class], \"tank\", units!B1:B2)", "#VALUE!"),
        ("=SUMIF(units![class], 1/0, units![hp])", "#DIV/0!"),
        ("=SUMIF(units![nosuch], 1)", "#REF!"),
        ("=COUNTIF(units![class], units![class])", "#VALUE!"),
        ("=SUMIF(units!A1:A2, \"*\", units!B4:B5)", "80"),
    ];
    let rows: Vec<Vec<Value>> = cases.iter().map(|(f, _)| vec![json!(f)]).collect();
    let ev = evaluate(&doc(vec![units, table("out", &["f"], &rows)]));
    for (i, (formula, expected)) in cases.iter().enumerate() {
        assert_eq!(ev.tables[1].text(i, 0), *expected, "{formula}");
    }
    assert_eq!(column(&ev, 0, "share"), ["0.454545454545455", "0.444444444444444", "0.545454545454545", "1", "45"]);

    // A criterion of another type, and a summed cell with an error.
    let d = doc(vec![table(
        "t",
        &["k", "v", "f"],
        &[
            vec![json!(true), json!(1), json!("=COUNTIF([k], TRUE)")],
            vec![json!(false), json!("=1/0"), json!("=COUNTIF([k], \"true\")")],
            vec![json!("x"), json!(3), json!("=SUMIF([k], \"x\", [v])")],
            vec![json!(5), json!(4), json!("=SUMIF([k], FALSE, [v])")],
            vec![json!("=1/0"), json!(5), json!("=COUNTIF([k], \"<>x\")")],
        ],
    )]);
    assert_eq!(column(&evaluate(&d), 0, "f"), ["1", "1", "3", "#DIV/0!", "3"]);
}

// ---------------------------------------------------------------------------
// References
// ---------------------------------------------------------------------------

/// Evaluates `formula` in an extra column `out` of every row of a table `t`.
fn eval_rows(columns: &[&str], data: &[Vec<Value>], formula: &str) -> Vec<String> {
    let mut all: Vec<&str> = columns.to_vec();
    all.push("out");
    let rows: Vec<Vec<Value>> = data
        .iter()
        .map(|row| {
            let mut row = row.clone();
            row.resize(columns.len(), Value::Null);
            row.push(json!(formula));
            row
        })
        .collect();
    let ev = evaluate(&doc(vec![table("t", &all, &rows)]));
    column(&ev, 0, "out")
}

fn items_table() -> CodexTable {
    table(
        "items",
        &["name", "price", "qty", "total"],
        &[
            vec![json!("sword"), json!(10), json!(2), json!("=price*qty")],
            vec![json!("shield"), json!(15.5), json!(1), json!("=[@price]*[@qty]")],
            vec![json!("potion"), json!(3), json!(10), json!("=B3*C3")],
        ],
    )
}

#[test]
fn every_reference_form_including_cross_table() {
    let cases = [
        ("=SUM(items![total])", "65.5"),
        ("=SUM(items!B1:C2)", "28.5"),
        ("=items![@price]", "3"),
        ("=items!B2", "15.5"),
        ("=items!$B$3 * 2", "6"),
        ("=B1 + $B$2", "94"),
        ("=SUM(B1:B3)", "97"),
        ("=items![@price]", "#REF!"),
        ("=SUM(items!B3:B1)", "28.5"),
        ("=SUM(items!B1:B99)", "28.5"),
        ("=SUM(items!Z1:Z2)", "#REF!"),
        ("=items!Z9", "#REF!"),
        ("=nosuch", "#NAME?"),
        ("=[nosuch]", "#REF!"),
        ("=nosuch!A1", "#REF!"),
        ("=[@nosuch]", "#REF!"),
        ("=items![price]*2", "#VALUE!"),
        ("=items!B1:B2", "#VALUE!"),
        ("=items!B1:B1", "10"),
        ("=COUNTA(items!A1:D3)", "12"),
        ("=items!A1 & \"!\"", "sword!"),
        ("=Z9", "#REF!"),
        ("=label", "r22"),
        ("=[@label] & label", "r23r23"),
        ("=COUNTA([label])", "27"),
        ("='my table'!A1 + SUM('o''brien'![x])", "15"),
        ("=summary!A1 & summary![@label]", "r0r26"),
    ];
    let rows: Vec<Vec<Value>> = cases.iter().enumerate().map(|(i, (f, _))| vec![json!(format!("r{i}")), json!(f)]).collect();
    let d = doc(vec![
        items_table(),
        table("summary", &["label", "value"], &rows),
        table("my table", &["x"], &[vec![json!(7)]]),
        table("o'brien", &["x"], &[vec![json!(8)]]),
    ]);
    let ev = evaluate(&d);
    assert_eq!(column(&ev, 0, "total"), ["20", "15.5", "30"]);
    for (i, (formula, expected)) in cases.iter().enumerate() {
        assert_eq!(ev.tables[1].text(i, 1), *expected, "row {i}: {formula}");
    }
    assert!(ev.cycles.is_empty());

    // Accessors of the evaluated document.
    assert_eq!(ev.value(0, 1, 1), &CellValue::Number(15.5));
    assert_eq!(ev.value(0, 99, 1), &CellValue::Empty);
    assert_eq!(ev.value(99, 0, 0), &CellValue::Empty);
    let items = ev.table("items").unwrap();
    assert_eq!((items.row_count, items.col_count()), (3, 4));
    assert_eq!(items.column_index("qty"), Some(2));
    assert_eq!(items.column_index("nosuch"), None);
    assert_eq!(items.row(2), [CellValue::Text("potion".into()), CellValue::Number(3.0), CellValue::Number(10.0), CellValue::Number(30.0)]);
    assert!(items.row(3).is_empty());
    assert!(ev.table("nosuch").is_none());
    assert_eq!(grid(&ev, 2), [["7"]]);
}

#[test]
fn a_column_named_like_a_cell_wins_over_the_cell() {
    let columns = ["B2", "x", "lv1"];
    let data = [vec![json!(5), json!(7), json!(9)], vec![json!(6), json!(8), json!(10)]];
    let cases = [
        ("=B2", ["5", "6"]),
        ("=$B$2", ["8", "8"]),
        ("=B$2", ["8", "8"]),
        ("=t!B2", ["8", "8"]),
        ("=[@B2]", ["5", "6"]),
        ("=lv1 * 2", ["18", "20"]),
        ("=SUM(B2:B2)", ["8", "8"]),
        ("=A1", ["5", "5"]),
        ("=B1 + B2", ["12", "13"]),
        ("=SUM([B2])", ["11", "11"]),
        ("=C2 - lv1", ["1", "0"]),
    ];
    for (formula, expected) in cases {
        assert_eq!(eval_rows(&columns, &data, formula), expected, "{formula}");
    }

    let columns = ["true", "força", "max hp", "a]b"];
    let data = [vec![json!(1), json!(2), json!(3), json!(4)]];
    let cases = [
        ("=[@true] + 1", "2"),
        ("=true", "TRUE"),
        ("=força * 2", "4"),
        ("=[@max hp] + 1", "4"),
        ("=[@a]]b]", "4"),
        ("=SUM([max hp], [a]]b])", "7"),
        ("=t![@força] & t!C1", "23"),
    ];
    for (formula, expected) in cases {
        assert_eq!(eval_rows(&columns, &data, formula), [expected], "{formula}");
    }
}

#[test]
fn empty_cells_text_and_comparisons_coerce_as_documented() {
    let empty = [vec![Value::Null]];
    let cases = [
        ("=a", ""),
        ("=a+1", "1"),
        ("=a&\"x\"", "x"),
        ("=a=0", "TRUE"),
        ("=a=\"\"", "TRUE"),
        ("=a=FALSE", "TRUE"),
        ("=a<1", "TRUE"),
        ("=LEN(a)", "0"),
        ("=IF(a, 1, 2)", "2"),
        ("=-a", "0"),
        ("=COUNTA(a)", "0"),
    ];
    for (formula, expected) in cases {
        assert_eq!(eval_rows(&["a"], &empty, formula), [expected], "{formula}");
    }
    let d = doc(vec![table("t", &["a", "f"], &[vec![Value::Null, json!("=a")]])]);
    assert_eq!(evaluate(&d).value(0, 0, 1), &CellValue::Empty);

    let numeric_text = [vec![json!("12")]];
    let cases = [("=a*2", "24"), ("=a+1", "13"), ("=a&\"!\"", "12!"), ("=SUM(a)", "0"), ("=SUM(a*1)", "12"), ("=a=12", "FALSE"), ("=-a", "-12"), ("=a", "12")];
    for (formula, expected) in cases {
        assert_eq!(eval_rows(&["a"], &numeric_text, formula), [expected], "{formula}");
    }
    let text = [vec![json!("abc")]];
    for (formula, expected) in [("=a*2", "#VALUE!"), ("=-a", "#VALUE!"), ("=a&1", "abc1"), ("=UPPER(a)", "ABC"), ("=NOT(a)", "#VALUE!")] {
        assert_eq!(eval_rows(&["a"], &text, formula), [expected], "{formula}");
    }
    // Stored values that are not scalars read as their JSON text; a forced-text apostrophe before `=` stays.
    let odd = [vec![json!([1, 2]), json!("'=x")]];
    assert_eq!(eval_rows(&["a", "b"], &odd, "=a & \"|\" & b"), ["[1,2]|'=x"]);

    let cases = [
        ("=\"abc\"=\"ABC\"", "TRUE"),
        ("=\"é\"=\"É\"", "TRUE"),
        ("=\"a\"<\"B\"", "TRUE"),
        ("=\"b\">\"a\"", "TRUE"),
        ("=1<\"a\"", "TRUE"),
        ("=\"a\"<TRUE", "TRUE"),
        ("=\"1\"=1", "FALSE"),
        ("=TRUE=1", "TRUE"),
        ("=FALSE=0", "TRUE"),
        ("=TRUE>0.5", "TRUE"),
        ("=0.1+0.2=0.3", "TRUE"),
        ("=1000000.0000001=1000000", "TRUE"),
        ("=1.001=1", "FALSE"),
        ("=1<>1", "FALSE"),
        ("=2>=2", "TRUE"),
        ("=2<=1", "FALSE"),
        ("=1==1", "TRUE"),
        ("=1!=2", "TRUE"),
        ("=0.3-0.1", "0.2"),
        ("=1/3*3=1", "TRUE"),
    ];
    for (formula, expected) in cases {
        assert_eq!(show(formula), expected, "{formula}");
    }
}

#[test]
fn stored_values_and_formula_detection() {
    assert!(is_formula(&json!("=1")));
    assert!(is_formula(&json!("  =1")));
    assert!(is_formula(&json!("=")));
    assert!(!is_formula(&json!("1=1")));
    assert!(!is_formula(&json!("'=1")));
    assert!(!is_formula(&json!(1)));
    assert_eq!(literal_value(None), CellValue::Empty);
    assert_eq!(literal_value(Some(&Value::Null)), CellValue::Empty);
    assert_eq!(literal_value(Some(&json!(2))), CellValue::Number(2.0));
    assert_eq!(literal_value(Some(&json!(-0.0))), CellValue::Number(0.0));
    assert_eq!(literal_value(Some(&json!(true))), CellValue::Bool(true));
    assert_eq!(literal_value(Some(&json!("x"))), CellValue::Text("x".into()));
    assert_eq!(literal_value(Some(&json!("=1"))), CellValue::Empty);
    assert_eq!(literal_value(Some(&json!({"a": 1}))), CellValue::Text("{\"a\":1}".into()));
    assert_eq!(CellValue::Number(2.0).as_number(), Some(2.0));
    assert_eq!(CellValue::Text("2".into()).as_number(), None);
    assert_eq!(CellValue::Error(CellError::Ref).as_error(), Some(CellError::Ref));
    assert!(CellValue::Error(CellError::Ref).is_error() && !CellValue::Empty.is_error() && CellValue::Empty.is_empty());
}

// ---------------------------------------------------------------------------
// Errors and cycles
// ---------------------------------------------------------------------------

#[test]
fn errors_propagate_through_dependents() {
    let d = doc(vec![table(
        "t",
        &["a", "b", "c", "d", "e", "f", "s", "s2", "s3"],
        &[vec![
            json!("=1/0"),
            json!("=a+1"),
            json!("=IFERROR(b, 0)"),
            json!("=SUM(a, 1)"),
            json!("=IF(TRUE, 1, a)"),
            json!("=b & \"x\""),
            json!("=1+"),
            json!("=s*2"),
            json!("=IFERROR(s2, \"bad\")"),
        ]],
    )]);
    let ev = evaluate(&d);
    assert_eq!(grid(&ev, 0), [["#DIV/0!", "#DIV/0!", "0", "#DIV/0!", "1", "#DIV/0!", "#ERROR!", "#ERROR!", "bad"]]);
    assert!(ev.cycles.is_empty());

    let cases = [
        ("=#REF!+1", "#REF!"),
        ("=#N/A", "#N/A"),
        ("=#REF! + #DIV/0!", "#REF!"),
        ("=#DIV/0! + #REF!", "#DIV/0!"),
        ("=1/0 = 1/0", "#DIV/0!"),
        ("=1/0", "#DIV/0!"),
        ("=1/(1-1)", "#DIV/0!"),
        ("=\"x\"+1", "#VALUE!"),
        ("=-\"x\"", "#VALUE!"),
        ("=1e308*10", "#NUM!"),
        ("=0^-1", "#DIV/0!"),
        ("=(0-8)^(1/3)", "#NUM!"),
        ("=1+nosuch", "#NAME?"),
        ("=NOSUCH()", "#NAME?"),
        ("=CONCAT(\"a\", 1/0)", "#DIV/0!"),
        ("=ABS(#NUM!)", "#NUM!"),
        ("=IFERROR(#CYCLE!, 1)", "1"),
    ];
    for (formula, expected) in cases {
        assert_eq!(show(formula), expected, "{formula}");
    }
}

#[test]
fn cycles_are_flagged_and_unrelated_cells_still_evaluate() {
    let d = doc(vec![table(
        "c",
        &["a", "b", "c", "d", "e", "f", "g", "h"],
        &[vec![
            json!("=b"),
            json!("=a+1"),
            json!("=c+1"),
            json!("=a+1"),
            json!("=2*21"),
            json!("=SUM([f])"),
            json!("=IF(FALSE, g, 1)"),
            json!("=IFERROR(d, \"broken\")"),
        ]],
    )]);
    let ev = evaluate(&d);
    assert_eq!(grid(&ev, 0), [["#CYCLE!", "#CYCLE!", "#CYCLE!", "#CYCLE!", "42", "#CYCLE!", "#CYCLE!", "broken"]]);
    let cell = |col: usize| CellId { table: 0, row: 0, col };
    // `d` only depends on the cycle: it shows the error but is not part of it.
    assert_eq!(ev.cycles, [cell(0), cell(1), cell(2), cell(5), cell(6)]);

    // A loop through three rows, a cell that reads it, and a cell that does not.
    let d = doc(vec![
        table("t", &["v"], &[vec![json!("=A2")], vec![json!("=A3")], vec![json!("=A1")], vec![json!("=1+1")], vec![json!("=SUM(A1:A3)")], vec![json!("=A4*3")]]),
        table("u", &["w"], &[vec![json!("=t!A2")], vec![json!("=t!A4")]]),
    ]);
    let ev = evaluate(&d);
    assert_eq!(column(&ev, 0, "v"), ["#CYCLE!", "#CYCLE!", "#CYCLE!", "2", "#CYCLE!", "6"]);
    assert_eq!(column(&ev, 1, "w"), ["#CYCLE!", "2"]);
    assert_eq!(ev.cycles, [CellId { table: 0, row: 0, col: 0 }, CellId { table: 0, row: 1, col: 0 }, CellId { table: 0, row: 2, col: 0 }]);

    // A loop through a range and through another table.
    let d = doc(vec![
        table("t", &["p", "q"], &[vec![json!("=SUM([q])"), json!("=u!A1")], vec![json!(5), json!(6)]]),
        table("u", &["x", "y"], &[vec![json!("=t!A1"), json!("=t!A2 + t!B2")]]),
    ]);
    let ev = evaluate(&d);
    assert_eq!(grid(&ev, 0), [["#CYCLE!", "#CYCLE!"], ["5", "6"]]);
    assert_eq!(grid(&ev, 1), [["#CYCLE!", "11"]]);
    assert_eq!(ev.cycles, [CellId { table: 0, row: 0, col: 0 }, CellId { table: 0, row: 0, col: 1 }, CellId { table: 1, row: 0, col: 0 }]);

    // A LOOKUP with a literal result column reads only the key and result columns of its own table;
    // with a computed result column it may read any cell of the table, itself included.
    let d = doc(vec![table(
        "items",
        &["name", "base", "which", "price", "any"],
        &[
            vec![json!("sword"), json!(10), json!("base"), json!("=LOOKUP(items, name, \"base\") * 2"), json!("=LOOKUP(items, name, which)")],
            vec![json!("bow"), json!(4), json!("base"), json!("=LOOKUP(items, \"sword\", 4) + 1"), json!(0)],
        ],
    )]);
    let ev = evaluate(&d);
    assert_eq!(column(&ev, 0, "price"), ["20", "21"]);
    assert_eq!(column(&ev, 0, "any"), ["#CYCLE!", "0"]);
    assert_eq!(ev.cycles, [CellId { table: 0, row: 0, col: 4 }]);

    // Rows that inherit from other rows of the same column: the dependency is the matched cell
    // alone when the keys are plain values, so only real loops are cycles.
    let inherit = "=LOOKUP(units, parent, \"hp\") * 2";
    let d = doc(vec![table(
        "units",
        &["name", "parent", "hp"],
        &[
            vec![json!("base"), Value::Null, json!(100)],
            vec![json!("boss"), json!("elite"), json!(inherit)],
            vec![json!("elite"), json!("base"), json!(inherit)],
            vec![json!("x"), json!("y"), json!(inherit)],
            vec![json!("y"), json!("x"), json!(inherit)],
            vec![json!("orphan"), json!("nobody"), json!(inherit)],
        ],
    )]);
    let ev = evaluate(&d);
    assert_eq!(column(&ev, 0, "hp"), ["100", "400", "200", "#CYCLE!", "#CYCLE!", "#N/A"]);
    assert_eq!(ev.cycles, [CellId { table: 0, row: 3, col: 2 }, CellId { table: 0, row: 4, col: 2 }]);
}

// ---------------------------------------------------------------------------
// LOOKUP
// ---------------------------------------------------------------------------

#[test]
fn lookup_finds_rows_across_tables() {
    let items = table(
        "items",
        &["name", "price", "tier"],
        &[
            vec![json!("sword"), json!(10), json!("A")],
            vec![json!("shield"), json!(15.5), json!("B")],
            vec![json!("potion"), json!(3), json!("C")],
            vec![json!("sword"), json!(99), json!("Z")],
            vec![json!(true), json!(1), json!("bool")],
            vec![json!(7), json!(70), json!("num")],
            vec![Value::Null, json!(5), json!("blank")],
        ],
    );
    let cases = [
        ("=LOOKUP(items, \"sword\", \"price\")", "10"),
        ("=LOOKUP(items, \"SHIELD\", \"price\")", "15.5"),
        ("=LOOKUP(\"items\", \"potion\", \"tier\")", "C"),
        ("=LOOKUP(items, \"potion\", 2)", "3"),
        ("=LOOKUP(items, \"potion\", 3)", "C"),
        ("=LOOKUP(items!A1:C3, \"shield\", 2)", "15.5"),
        ("=LOOKUP(items!A1:B3, \"shield\", 3)", "#REF!"),
        ("=LOOKUP(items!A1:B3, \"shield\", \"tier\")", "B"),
        ("=LOOKUP(items!A1:C2, \"potion\", 2)", "#N/A"),
        ("=LOOKUP(items![name], \"potion\", \"tier\")", "C"),
        ("=LOOKUP(items![tier], \"b\", \"name\")", "shield"),
        ("=LOOKUP(items!B1:C7, 15.5, 2)", "B"),
        ("=LOOKUP(items, \"axe\", \"price\")", "#N/A"),
        ("=LOOKUP(items, \"sword\", \"nosuch\")", "#REF!"),
        ("=LOOKUP(items, \"sword\", 0)", "#VALUE!"),
        ("=LOOKUP(items, \"sword\", 1.5)", "#VALUE!"),
        ("=LOOKUP(items, \"sword\", 4)", "#REF!"),
        ("=LOOKUP(items, \"sword\", TRUE)", "#VALUE!"),
        ("=LOOKUP(nosuch, \"sword\", \"price\")", "#NAME?"),
        ("=LOOKUP(\"nosuch\", \"sword\", \"price\")", "#REF!"),
        ("=LOOKUP(items, 1/0, \"price\")", "#DIV/0!"),
        ("=LOOKUP(items, TRUE, \"tier\")", "bool"),
        ("=LOOKUP(items, 7, \"price\")", "70"),
        ("=LOOKUP(items, 3+4, 2)", "70"),
        ("=LOOKUP(items, \"7\", 2)", "#N/A"),
        ("=LOOKUP(5, \"a\", 1)", "#VALUE!"),
        ("=LOOKUP(items!A1:C3, \"sword\", \"price\") + LOOKUP(items, \"shield\", \"price\")", "25.5"),
        ("=IFERROR(LOOKUP(items, \"axe\", \"price\"), 0)", "0"),
        ("=LOOKUP(items, \"\", \"price\")", "#N/A"),
    ];
    let rows: Vec<Vec<Value>> = cases.iter().map(|(f, _)| vec![json!(f)]).collect();
    let loot = table(
        "loot",
        &["item", "cost"],
        &[
            vec![json!("sword"), json!("=LOOKUP(items, item, \"price\")")],
            vec![json!("POTION"), json!("=LOOKUP(items, item, \"price\")")],
            vec![Value::Null, json!("=LOOKUP(items, item, \"price\")")],
            vec![json!("shield"), json!("=LOOKUP(items, [@item], \"price\") * 2")],
        ],
    );
    // In the first argument a table name wins over a column of the same name.
    let shop = table("shop", &["items", "out"], &[vec![json!("potion"), json!("=LOOKUP(items, items, \"price\")")]]);
    let ev = evaluate(&doc(vec![items, table("out", &["f"], &rows), loot, shop]));
    for (i, (formula, expected)) in cases.iter().enumerate() {
        assert_eq!(ev.tables[1].text(i, 0), *expected, "{formula}");
    }
    assert_eq!(column(&ev, 2, "cost"), ["10", "3", "#N/A", "31"]);
    assert_eq!(column(&ev, 3, "out"), ["3"]);
}

// ---------------------------------------------------------------------------
// Recalculation at scale, live preview
// ---------------------------------------------------------------------------

#[test]
fn five_thousand_rows_recalculate_quickly_and_exactly() {
    let n = 5000usize;
    let tiers: Vec<Vec<Value>> = (0..5).map(|k| vec![json!(format!("c{k}")), json!(k as f64 * 1.5)]).collect();
    let rows: Vec<Vec<Value>> = (0..n)
        .map(|i| {
            vec![
                json!(i + 1),
                json!(format!("c{}", i % 5)),
                json!(100 + i % 7),
                json!(10 + i % 3),
                json!("=hp*atk/10"),
                json!("=dps / SUM([dps])"),
                json!("=LOOKUP(tiers, class, \"bonus\")"),
                json!("=SUMIF([class], class, [dps])"),
                if i == 0 { json!("=dps") } else { json!(format!("=I{i} + dps")) },
                json!("=LOOKUP(units, id, \"hp\")"),
                json!("=dps - AVERAGE([dps])"),
            ]
        })
        .collect();
    let columns = ["id", "class", "hp", "atk", "dps", "share", "bonus", "class_total", "running", "self_hp", "delta"];
    let d = doc(vec![table("tiers", &["class", "bonus"], &tiers), table("units", &columns, &rows)]);

    let started = std::time::Instant::now();
    let ev = evaluate(&d);
    let elapsed = started.elapsed();
    // A loose bound: it catches a quadratic recalculation (minutes), not a busy machine.
    assert!(elapsed.as_secs_f64() < 30.0, "recalculation took {elapsed:?}");

    let dps: Vec<f64> = (0..n).map(|i| ((100 + i % 7) as f64 * (10 + i % 3) as f64) / 10.0).collect();
    let mut total = 0.0;
    let mut class_total = [0.0f64; 5];
    for (i, v) in dps.iter().enumerate() {
        total += v;
        class_total[i % 5] += v;
    }
    let average = total / n as f64;
    let units = &ev.tables[1];
    let mut running = 0.0;
    let mut share_sum = 0.0;
    for i in 0..n {
        running += dps[i];
        assert_eq!(units.value(i, 4), &CellValue::Number(dps[i]), "dps {i}");
        assert_eq!(units.value(i, 5), &CellValue::Number(dps[i] / total), "share {i}");
        assert_eq!(units.value(i, 6), &CellValue::Number((i % 5) as f64 * 1.5), "bonus {i}");
        assert_eq!(units.value(i, 7), &CellValue::Number(class_total[i % 5]), "class total {i}");
        assert_eq!(units.value(i, 8), &CellValue::Number(running), "running {i}");
        assert_eq!(units.value(i, 9), &CellValue::Number((100 + i % 7) as f64), "self hp {i}");
        assert_eq!(units.value(i, 10), &CellValue::number(dps[i] - average), "delta {i}");
        share_sum += units.value(i, 5).as_number().unwrap();
    }
    assert!((share_sum - 1.0).abs() < 1e-9);
    assert!(ev.cycles.is_empty());

    // Editing operations on the same document stay fast too.
    let mut edited = d.clone();
    let started = std::time::Instant::now();
    assert_eq!(rename_column(&mut edited, 1, 4, "damage").unwrap(), 4 * n);
    assert_eq!(insert_row(&mut edited, 1, 0).unwrap(), n - 1);
    assert_eq!(delete_row(&mut edited, 1, 0).unwrap(), n - 1);
    let order = sort_rows(&mut edited, 1, 4, SortDirection::Descending).unwrap();
    let elapsed = started.elapsed();
    assert!(elapsed.as_secs_f64() < 30.0, "editing took {elapsed:?}");
    assert_eq!(order.len(), n);
    assert_eq!(cell_text(&edited.tables[1], 0, 5), "=damage / SUM([damage])");
    let sorted = evaluate(&edited);
    let first = sorted.tables[1].value(0, 4).as_number().unwrap();
    let last = sorted.tables[1].value(n - 1, 4).as_number().unwrap();
    assert_eq!((first, last), (127.2, 100.0));

    // A whole ring of 5000 cells is one cycle; the walk over it does not recurse.
    let ring: Vec<Vec<Value>> = (0..n).map(|i| vec![json!(format!("=A{}", (i + 1) % n + 1))]).collect();
    let ev = evaluate(&doc(vec![table("ring", &["v"], &ring)]));
    assert_eq!(ev.cycles.len(), n);
    assert_eq!(ev.value(0, n / 2, 0), &CellValue::Error(CellError::Cycle));
}

#[test]
fn live_preview_evaluates_against_the_evaluated_document() {
    let ev = evaluate(&doc(vec![items_table()]));
    assert_eq!(ev.eval_formula(0, 0, "=price * 3"), CellValue::Number(30.0));
    assert_eq!(ev.eval_formula(0, 1, "price * 3"), CellValue::Number(46.5));
    assert_eq!(ev.eval_formula(0, 2, "=name & \": \" & total"), CellValue::Text("potion: 30".into()));
    assert_eq!(ev.eval_formula(0, 0, "=SUM([total]) / COUNT([total])"), CellValue::number(65.5 / 3.0));
    assert_eq!(ev.eval_formula(0, 0, "=LOOKUP(items, \"shield\", \"total\")"), CellValue::Number(15.5));
    assert_eq!(ev.eval_formula(0, 0, "=price *"), CellValue::Error(CellError::Syntax));
    assert_eq!(ev.eval_formula(0, 9, "=price"), CellValue::Error(CellError::Ref));
    assert_eq!(ev.eval_formula(0, 9, "=$B$1"), CellValue::Number(10.0));
    assert_eq!(ev.eval_formula(7, 0, "=1"), CellValue::Error(CellError::Ref));
    assert_eq!(ev.eval_formula(0, 0, "=-0"), CellValue::Number(0.0));
}

#[test]
fn the_row_evaluator_of_formulas_rs_agrees_on_its_own_syntax() {
    let columns: Vec<String> = ["dmg", "bonus", "total", "f"].iter().map(|c| c.to_string()).collect();
    let formulas = [
        "=dmg + bonus * 2",
        "=CLAMP(dmg, 0, 10)",
        "=IF(dmg > 5, 1, 0)",
        "=-dmg^2",
        "=2^3^2",
        "=2^-2",
        "=ROUND(dmg / 3)",
        "=AVG(dmg, bonus)",
        "=LERP(0, 100, 0.25)",
        "=MIN(dmg, bonus) + MAX(dmg, bonus)",
        "=total * 2",
        "=SUM(dmg, bonus, 1) - ABS(0 - bonus)",
        "=FLOOR(dmg / 5) + CEIL(bonus / 2)",
        "=dmg >= 12",
        "=(dmg - bonus) * (dmg + bonus) / 3",
    ];
    for formula in formulas {
        let mut row = BTreeMap::new();
        row.insert("dmg".to_owned(), json!(12));
        row.insert("bonus".to_owned(), json!(3.5));
        row.insert("total".to_owned(), json!("=dmg + bonus"));
        row.insert("f".to_owned(), json!(formula));
        let legacy = creative::evaluate_table_row(&columns, &row);
        let d = doc(vec![CodexTable { name: "t".into(), columns: columns.clone(), rows: vec![row] }]);
        let ev = evaluate(&d);
        let mine = match ev.value(0, 0, 3) {
            CellValue::Number(n) => *n,
            CellValue::Bool(b) => f64::from(u8::from(*b)),
            other => panic!("{formula}: {other:?}"),
        };
        assert_eq!(legacy.get("f"), Some(&mine), "{formula}");
        assert_eq!(legacy.get("total"), ev.value(0, 0, 2).as_number().as_ref(), "{formula}");
    }
}

// ---------------------------------------------------------------------------
// Cell input
// ---------------------------------------------------------------------------

#[test]
fn typed_input_becomes_the_value_to_store() {
    let cases: [(&str, Value); 37] = [
        ("", Value::Null),
        ("   ", Value::Null),
        ("12", json!(12)),
        (" 12 ", json!(12)),
        ("+5", json!(5)),
        ("-0", json!(0)),
        ("-1.5", json!(-1.5)),
        (".5", json!(0.5)),
        ("1.0", json!(1)),
        ("5.", json!(5)),
        ("-0.0", json!(0)),
        ("1e3", json!(1000)),
        ("2.5e-1", json!(0.25)),
        ("9223372036854775808", json!(9223372036854775808.0)),
        ("1e400", json!("1e400")),
        ("1e", json!("1e")),
        ("1-2", json!("1-2")),
        ("-", json!("-")),
        ("1,5", json!("1,5")),
        ("0x10", json!("0x10")),
        ("12abc", json!("12abc")),
        ("NaN", json!("NaN")),
        ("inf", json!("inf")),
        ("true", json!(true)),
        ("FALSE", json!(false)),
        (" True ", json!(true)),
        ("abc", json!("abc")),
        ("  abc ", json!("  abc ")),
        ("=1+2", json!("=1+2")),
        ("  =a", json!("  =a")),
        ("'12", json!("12")),
        ("'true", json!("true")),
        ("'", json!("")),
        ("''x", json!("'x")),
        ("'=1", json!("'=1")),
        ("' =1", json!("' =1")),
        ("' x", json!(" x")),
    ];
    for (typed, stored) in &cases {
        assert_eq!(&parse_input(typed), stored, "{typed:?}");
    }

    let cases: [(Value, &str); 17] = [
        (Value::Null, ""),
        (json!(true), "TRUE"),
        (json!(false), "FALSE"),
        (json!(12), "12"),
        (json!(-3), "-3"),
        (json!(1.5), "1.5"),
        (json!(1000.0), "1000"),
        (json!(1e20), "1e+20"),
        (json!("abc"), "abc"),
        (json!("12"), "'12"),
        (json!(" 12"), "' 12"),
        (json!("true"), "'true"),
        (json!(""), "'"),
        (json!(" "), "' "),
        (json!("'x"), "''x"),
        (json!("=a+1"), "=a+1"),
        (json!([1, 2]), "[1,2]"),
    ];
    for (stored, shown) in &cases {
        assert_eq!(cell_input_text(stored), *shown, "{stored:?}");
    }

    // What the editor shows always reads back as the stored value.
    let pieces = ["=", "'", " ", "1", "2", ".", "-", "e", "true", "FALSE", "a", "é", "\"", "\t", ",", "+"];
    let mut rng = Rng(0x5EED_CAFE);
    for _ in 0..4000 {
        let text: String = (0..rng.below(6)).map(|_| *rng.pick(&pieces)).collect();
        let stored = Value::String(text.clone());
        assert_eq!(parse_input(&cell_input_text(&stored)), stored, "{text:?}");
        // And what was typed is shown again in a form that stores the same value.
        let typed = parse_input(&text);
        assert_eq!(parse_input(&cell_input_text(&typed)), typed, "{text:?}");
    }
    for stored in [Value::Null, json!(true), json!(false), json!(0), json!(-7), json!(2.5), json!(1e300), json!(-1e-7), json!(i64::MAX), json!(i64::MIN)] {
        assert_eq!(parse_input(&cell_input_text(&stored)), stored, "{stored:?}");
    }
    // A float without a fraction comes back as the integer.
    assert_eq!(parse_input(&cell_input_text(&json!(3.0))), json!(3));
}

#[test]
fn cells_are_set_and_read_by_position() {
    let mut t = table("t", &["a", "b"], &[vec![json!(1), json!("x")]]);
    assert_eq!(set_cell(&mut t, 0, 0, json!(2)), Ok(true));
    assert_eq!(set_cell(&mut t, 0, 0, json!(2)), Ok(false));
    assert_eq!(set_cell(&mut t, 0, 1, Value::Null), Ok(true));
    assert!(!t.rows[0].contains_key("b"));
    assert_eq!(set_cell(&mut t, 0, 1, Value::Null), Ok(false));
    assert_eq!(set_cell(&mut t, 1, 0, json!(1)), Err(EditError::RowOutOfRange { row: 1, rows: 1 }));
    assert_eq!(set_cell(&mut t, 0, 2, json!(1)), Err(EditError::ColumnOutOfRange { col: 2, columns: 2 }));
    assert_eq!(set_cell_input(&mut t, 0, 1, "=a*2"), Ok(true));
    assert_eq!(cell_text(&t, 0, 1), "=a*2");
    assert_eq!(cell_value(&t, 0, 1), Some(&json!("=a*2")));
    assert_eq!(cell_value(&t, 0, 5), None);
    assert_eq!(cell_value(&t, 5, 0), None);
    assert_eq!(cell_text(&t, 9, 9), "");
    assert_eq!(evaluate(&doc(vec![t.clone()])).value(0, 0, 1), &CellValue::Number(4.0));

    assert_eq!(set_cell_input(&mut t, 0, 0, "'007"), Ok(true));
    assert_eq!(t.rows[0]["a"], json!("007"));
    assert_eq!(cell_text(&t, 0, 0), "'007");
    assert_eq!(set_cell_input(&mut t, 0, 0, "007"), Ok(true));
    assert_eq!(t.rows[0]["a"], json!(7));
    assert_eq!(set_cell_input(&mut t, 0, 0, "  "), Ok(true));
    assert_eq!(cell_value(&t, 0, 0), None);
    assert_eq!(cell_text(&t, 0, 0), "");
    // A stored `null` reads as an empty cell too.
    t.rows[0].insert("a".into(), Value::Null);
    assert_eq!(cell_value(&t, 0, 0), None);
    assert_eq!(set_cell(&mut t, 0, 0, Value::Null), Ok(false));

    assert_eq!(EditError::RowOutOfRange { row: 1, rows: 1 }.to_string(), "row 1 is outside the table (1 rows)");
    assert_eq!(EditError::ColumnOutOfRange { col: 2, columns: 2 }.to_string(), "column 2 is outside the table (2 columns)");
    assert_eq!(EditError::NoSuchTable { table: 3 }.to_string(), "no table with index 3");
    assert_eq!(EditError::EmptyName.to_string(), "the name is empty");
    assert_eq!(EditError::DuplicateName { name: "hp".into() }.to_string(), "the name `hp` is already used");
}

// ---------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------

/// Formula texts of one column, by column name; a literal cell shows as its editor text.
fn texts(d: &CodexDoc, t: usize, name: &str) -> Vec<String> {
    let table = &d.tables[t];
    let c = table.columns.iter().position(|n| n == name).unwrap();
    (0..table.rows.len()).map(|r| cell_text(table, r, c)).collect()
}

fn rows_doc() -> CodexDoc {
    doc(vec![
        table(
            "t",
            &["v", "f"],
            &[
                vec![json!(10), json!("=A1*2")],
                vec![json!(20), json!("=SUM(A1:A3)")],
                vec![json!(30), json!("=A2+A3")],
                vec![json!(40), json!("=v+A$1+$A4")],
            ],
        ),
        table("u", &["x"], &[vec![json!("=t!A2")], vec![json!("=SUM(t!A2:A3)")], vec![json!("=t!B1 & \"\"")], vec![json!("=SUM(t!A1:A1)")]]),
    ])
}

#[test]
fn inserting_and_deleting_rows_adjusts_cell_references() {
    let original = rows_doc();
    let ev = evaluate(&original);
    assert_eq!(column(&ev, 0, "f"), ["20", "60", "50", "90"]);
    assert_eq!(column(&ev, 1, "x"), ["20", "50", "20", "10"]);

    let mut d = original.clone();
    assert_eq!(insert_row(&mut d, 0, 1), Ok(5));
    assert_eq!(texts(&d, 0, "f"), ["=A1*2", "", "=SUM(A1:A4)", "=A3+A4", "=v+A$1+$A5"]);
    assert_eq!(texts(&d, 1, "x"), ["=t!A3", "=SUM(t!A3:A4)", "=t!B1 & \"\"", "=SUM(t!A1:A1)"]);
    let ev = evaluate(&d);
    assert_eq!(column(&ev, 0, "v"), ["10", "", "20", "30", "40"]);
    assert_eq!(column(&ev, 0, "f"), ["20", "", "60", "50", "90"]);
    assert_eq!(column(&ev, 1, "x"), ["20", "50", "20", "10"]);

    // Deleting the inserted row gives the original document back, byte for byte.
    assert_eq!(delete_row(&mut d, 0, 1), Ok(5));
    assert_eq!(d, original);

    // Deleting a row that formulas point at.
    assert_eq!(delete_row(&mut d, 0, 1), Ok(4));
    assert_eq!(texts(&d, 0, "f"), ["=A1*2", "=#REF!+A2", "=v+A$1+$A3"]);
    assert_eq!(texts(&d, 1, "x"), ["=#REF!", "=SUM(t!A2:A2)", "=t!B1 & \"\"", "=SUM(t!A1:A1)"]);
    let ev = evaluate(&d);
    assert_eq!(column(&ev, 0, "f"), ["20", "#REF!", "90"]);
    assert_eq!(column(&ev, 1, "x"), ["#REF!", "30", "20", "10"]);

    // A range whose only row is deleted, and rows appended at the end.
    assert_eq!(delete_row(&mut d, 0, 0), Ok(5));
    assert_eq!(texts(&d, 0, "f"), ["=#REF!+A1", "=v+#REF!+$A2"]);
    assert_eq!(texts(&d, 1, "x"), ["=#REF!", "=SUM(t!A1:A1)", "=#REF! & \"\"", "=SUM(#REF!)"]);
    assert_eq!(insert_row(&mut d, 0, 2), Ok(0));
    assert_eq!(d.tables[0].rows.len(), 3);
    assert!(d.tables[0].rows[2].is_empty());

    assert_eq!(insert_row(&mut d, 9, 0), Err(EditError::NoSuchTable { table: 9 }));
    assert_eq!(insert_row(&mut d, 0, 4), Err(EditError::RowOutOfRange { row: 4, rows: 3 }));
    assert_eq!(delete_row(&mut d, 0, 3), Err(EditError::RowOutOfRange { row: 3, rows: 3 }));
    assert_eq!(duplicate_row(&mut d, 0, 3), Err(EditError::RowOutOfRange { row: 3, rows: 3 }));
    assert_eq!(move_row(&mut d, 0, 0, 3), Err(EditError::RowOutOfRange { row: 3, rows: 3 }));
    assert_eq!(move_row(&mut d, 1, 9, 0), Err(EditError::RowOutOfRange { row: 9, rows: 4 }));
}

#[test]
fn duplicating_and_moving_rows() {
    let mut d = rows_doc();
    assert_eq!(duplicate_row(&mut d, 0, 2), Ok(1));
    assert_eq!(texts(&d, 0, "f"), ["=A1*2", "=SUM(A1:A3)", "=A2+A3", "=A3+A4", "=v+A$1+$A5"]);
    assert_eq!(texts(&d, 1, "x"), ["=t!A2", "=SUM(t!A2:A3)", "=t!B1 & \"\"", "=SUM(t!A1:A1)"]);
    let ev = evaluate(&d);
    assert_eq!(column(&ev, 0, "v"), ["10", "20", "30", "30", "40"]);
    assert_eq!(column(&ev, 0, "f"), ["20", "60", "50", "60", "90"]);

    // The copy of the last row keeps its `$` parts and moves the others.
    let mut d = rows_doc();
    assert_eq!(duplicate_row(&mut d, 0, 3), Ok(0));
    assert_eq!(texts(&d, 0, "f"), ["=A1*2", "=SUM(A1:A3)", "=A2+A3", "=v+A$1+$A4", "=v+A$1+$A5"]);
    assert_eq!(column(&evaluate(&d), 0, "f"), ["20", "60", "50", "90", "90"]);

    // Single cells and one-row ranges follow a moved row; taller ranges keep their place.
    let mut d = rows_doc();
    assert_eq!(move_row(&mut d, 0, 0, 2), Ok(6));
    assert_eq!(texts(&d, 0, "v"), ["20", "30", "10", "40"]);
    assert_eq!(texts(&d, 0, "f"), ["=SUM(A1:A3)", "=A1+A2", "=A3*2", "=v+A$3+$A4"]);
    assert_eq!(texts(&d, 1, "x"), ["=t!A1", "=SUM(t!A2:A3)", "=t!B3 & \"\"", "=SUM(t!A3:A3)"]);
    let ev = evaluate(&d);
    assert_eq!(column(&ev, 0, "f"), ["60", "50", "20", "90"]);
    assert_eq!(column(&ev, 1, "x"), ["20", "40", "20", "10"]);
    // Moving it back restores every formula.
    assert_eq!(move_row(&mut d, 0, 2, 0), Ok(6));
    assert_eq!(d, rows_doc());
    assert_eq!(move_row(&mut d, 0, 1, 1), Ok(0));
    assert_eq!(move_row(&mut d, 0, 3, 0), Ok(6));
    assert_eq!(texts(&d, 0, "f"), ["=v+A$2+$A1", "=A2*2", "=SUM(A1:A3)", "=A3+A4"]);
    assert_eq!(column(&evaluate(&d), 0, "f"), ["90", "20", "70", "50"]);
}

// ---------------------------------------------------------------------------
// Columns
// ---------------------------------------------------------------------------

fn columns_doc() -> CodexDoc {
    doc(vec![
        table(
            "t",
            &["a", "b", "c"],
            &[
                vec![json!(1), json!(2), json!("=A1+B1")],
                vec![json!(3), json!(4), json!("=SUM(A1:A3)")],
                vec![json!(5), json!(6), json!("=a*b + $B$1")],
            ],
        ),
        table("u", &["x"], &[vec![json!("=t!B2")], vec![json!("=SUM(t![b])")], vec![json!("=t!C1")], vec![json!("=SUM(t!A1:B3)")]]),
    ])
}

#[test]
fn inserting_deleting_and_moving_columns() {
    let original = columns_doc();
    let ev = evaluate(&original);
    assert_eq!(column(&ev, 0, "c"), ["3", "9", "32"]);
    assert_eq!(column(&ev, 1, "x"), ["4", "12", "3", "21"]);

    let mut d = original.clone();
    assert_eq!(insert_column(&mut d, 0, 1, "n"), Ok(5));
    assert_eq!(d.tables[0].columns, ["a", "n", "b", "c"]);
    assert_eq!(texts(&d, 0, "c"), ["=A1+C1", "=SUM(A1:A3)", "=a*b + $C$1"]);
    assert_eq!(texts(&d, 1, "x"), ["=t!C2", "=SUM(t![b])", "=t!D1", "=SUM(t!A1:C3)"]);
    let ev = evaluate(&d);
    assert_eq!(column(&ev, 0, "c"), ["3", "9", "32"]);
    assert_eq!(column(&ev, 0, "n"), ["", "", ""]);
    assert_eq!(column(&ev, 1, "x"), ["4", "12", "3", "21"]);
    assert_eq!(delete_column(&mut d, 0, 1), Ok(5));
    assert_eq!(d, original);

    // Deleting a column that formulas use, by name and by address.
    assert_eq!(delete_column(&mut d, 0, 1), Ok(6));
    assert_eq!(d.tables[0].columns, ["a", "c"]);
    assert!(d.tables[0].rows.iter().all(|row| !row.contains_key("b")));
    assert_eq!(texts(&d, 0, "c"), ["=A1+#REF!", "=SUM(A1:A3)", "=a*#REF! + #REF!"]);
    assert_eq!(texts(&d, 1, "x"), ["=#REF!", "=SUM(#REF!)", "=t!B1", "=SUM(t!A1:A3)"]);
    let ev = evaluate(&d);
    assert_eq!(column(&ev, 0, "c"), ["#REF!", "9", "#REF!"]);
    assert_eq!(column(&ev, 1, "x"), ["#REF!", "#REF!", "#REF!", "9"]);

    // Single cells and one-column ranges follow a moved column; wider ranges keep their place.
    let mut d = original.clone();
    assert_eq!(move_column(&mut d, 0, 0, 2), Ok(5));
    assert_eq!(d.tables[0].columns, ["b", "c", "a"]);
    assert_eq!(texts(&d, 0, "c"), ["=C1+A1", "=SUM(C1:C3)", "=a*b + $A$1"]);
    assert_eq!(texts(&d, 1, "x"), ["=t!A2", "=SUM(t![b])", "=t!B1", "=SUM(t!A1:B3)"]);
    let ev = evaluate(&d);
    assert_eq!(column(&ev, 0, "c"), ["3", "9", "32"]);
    assert_eq!(column(&ev, 1, "x"), ["4", "12", "3", "56"]);
    assert_eq!(move_column(&mut d, 0, 2, 0), Ok(5));
    assert_eq!(d, original);
    assert_eq!(move_column(&mut d, 0, 1, 1), Ok(0));

    // Appending a column, and the refusals.
    assert_eq!(insert_column(&mut d, 0, 3, "last"), Ok(0));
    assert_eq!(d.tables[0].columns, ["a", "b", "c", "last"]);
    assert_eq!(insert_column(&mut d, 0, 5, "x"), Err(EditError::ColumnOutOfRange { col: 5, columns: 4 }));
    assert_eq!(insert_column(&mut d, 0, 0, "b"), Err(EditError::DuplicateName { name: "b".into() }));
    assert_eq!(insert_column(&mut d, 0, 0, " "), Err(EditError::EmptyName));
    assert_eq!(insert_column(&mut d, 4, 0, "x"), Err(EditError::NoSuchTable { table: 4 }));
    assert_eq!(delete_column(&mut d, 0, 4), Err(EditError::ColumnOutOfRange { col: 4, columns: 4 }));
    assert_eq!(move_column(&mut d, 0, 0, 4), Err(EditError::ColumnOutOfRange { col: 4, columns: 4 }));

    let t = table("t", &["a", "a_2", "b"], &[]);
    assert_eq!(unique_column_name(&t, "a"), "a_3");
    assert_eq!(unique_column_name(&t, "b"), "b_2");
    assert_eq!(unique_column_name(&t, "c"), "c");
    assert_eq!(unique_column_name(&t, "  "), "column");
}

#[test]
fn a_new_column_name_never_captures_a_cell_address() {
    // `B1` is a cell here; once a column is called `B1` the bare text would mean that column.
    let start = doc(vec![table("t", &["a", "b", "f"], &[vec![json!(1), json!(2), json!("=B1*10 + a")], vec![json!(3), json!(4), json!("=B1 + B2")]])]);
    assert_eq!(column(&evaluate(&start), 0, "f"), ["21", "6"]);

    let mut d = start.clone();
    assert_eq!(insert_column(&mut d, 0, 3, "B1"), Ok(2));
    assert_eq!(texts(&d, 0, "f"), ["=t!B1*10 + a", "=t!B1 + B2"]);
    assert_eq!(column(&evaluate(&d), 0, "f"), ["21", "6"]);

    let mut d = start.clone();
    assert_eq!(rename_column(&mut d, 0, 0, "B1"), Ok(2));
    assert_eq!(texts(&d, 0, "f"), ["=t!B1*10 + [@B1]", "=t!B1 + B2"]);
    assert_eq!(column(&evaluate(&d), 0, "f"), ["21", "6"]);
    // Back to a plain name: a reference written with brackets keeps them, the qualified cells stay.
    assert_eq!(rename_column(&mut d, 0, 0, "a"), Ok(1));
    assert_eq!(texts(&d, 0, "f"), ["=t!B1*10 + [@a]", "=t!B1 + B2"]);
    assert_eq!(column(&evaluate(&d), 0, "f"), ["21", "6"]);

    // A column that was named like a cell: the bare name is the column, before and after.
    let mut d = doc(vec![table("t", &["B2", "x", "f"], &[vec![json!(5), json!(7), json!("=B2 + $B$1")], vec![json!(6), json!(8), json!("=B2 + t!B2")]])]);
    assert_eq!(column(&evaluate(&d), 0, "f"), ["12", "14"]);
    assert_eq!(rename_column(&mut d, 0, 0, "hp"), Ok(2));
    assert_eq!(texts(&d, 0, "f"), ["=hp + $B$1", "=hp + t!B2"]);
    assert_eq!(column(&evaluate(&d), 0, "f"), ["12", "14"]);
    // Deleting it turns the name into `#REF!`, never into the cell B2.
    let mut d = doc(vec![table("t", &["B2", "x", "f"], &[vec![json!(5), json!(7), json!("=B2 + 1")], vec![json!(6), json!(8), json!("=B2 + 1")]])]);
    assert_eq!(delete_column(&mut d, 0, 0), Ok(2));
    assert_eq!(texts(&d, 0, "f"), ["=#REF! + 1", "=#REF! + 1"]);

    // A moved or shifted address that lands on a column name is qualified as well.
    let mut d = doc(vec![table("t", &["A2", "f"], &[vec![json!(1), json!("=A1 + 0")], vec![json!(2), json!("=t!A1")]])]);
    assert_eq!(column(&evaluate(&d), 0, "f"), ["1", "1"]);
    assert_eq!(move_row(&mut d, 0, 0, 1), Ok(2));
    assert_eq!(texts(&d, 0, "f"), ["=t!A2", "=t!A2 + 0"]);
    assert_eq!(column(&evaluate(&d), 0, "f"), ["1", "1"]);
    assert_eq!(shift_formula(&d.tables[0], "=A1*2", 1, 0), "=t!A2*2");
}

fn units_doc() -> CodexDoc {
    doc(vec![
        table(
            "units",
            &["name", "hp", "hp_max", "note", "f1", "f2", "f3", "f4", "f5", "f6", "f7"],
            &[vec![
                json!("orc"),
                json!(10),
                json!(20),
                json!("hp"),
                json!("=hp + hp_max + B1"),
                json!("=IF(note = \"hp\", [@hp], hp_max) & \" hp\""),
                json!("=SUM([hp]) / COUNT( [hp] )"),
                json!("=  hp * 2  +  hp_max"),
                json!("=LOOKUP(units, \"orc\", \"hp\") + LOOKUP(\"units\", name, \"hp_max\")"),
                json!("=SUM(units![hp]) + units![@hp] + units!B1"),
                json!("=hp +"),
            ]],
        ),
        table(
            "other",
            &["hp", "g1", "g2"],
            &[vec![json!(7), json!("=hp + SUM(units![hp])"), json!("=LOOKUP(units, \"orc\", \"hp\") & \"hp\" & LOOKUP(other, 7, \"hp\")")]],
        ),
    ])
}

#[test]
fn renaming_a_column_rewrites_only_reference_tokens() {
    let expected_units = ["orc", "10", "20", "hp", "40", "10 hp", "10", "40", "30", "30", "#ERROR!"];
    let expected_other = ["7", "17", "10hp7"];
    let mut d = units_doc();
    let ev = evaluate(&d);
    assert_eq!(grid(&ev, 0), [expected_units]);
    assert_eq!(grid(&ev, 1), [expected_other]);

    assert_eq!(rename_column(&mut d, 0, 1, "health"), Ok(8));
    let units = &d.tables[0];
    assert_eq!(units.columns, ["name", "health", "hp_max", "note", "f1", "f2", "f3", "f4", "f5", "f6", "f7"]);
    assert_eq!(units.rows[0]["health"], json!(10));
    assert!(!units.rows[0].contains_key("hp"));
    assert_eq!(units.rows[0]["note"], json!("hp"));
    let formulas: Vec<String> = (4..11).map(|c| cell_text(units, 0, c)).collect();
    assert_eq!(
        formulas,
        [
            "=health + hp_max + B1",
            "=IF(note = \"hp\", [@health], hp_max) & \" hp\"",
            "=SUM([health]) / COUNT( [health] )",
            "=  health * 2  +  hp_max",
            "=LOOKUP(units, \"orc\", \"health\") + LOOKUP(\"units\", name, \"hp_max\")",
            "=SUM(units![health]) + units![@health] + units!B1",
            "=hp +",
        ]
    );
    // The other table has its own `hp`: only what points into `units` changed.
    assert_eq!(d.tables[1].columns, ["hp", "g1", "g2"]);
    assert_eq!(texts(&d, 1, "g1"), ["=hp + SUM(units![health])"]);
    assert_eq!(texts(&d, 1, "g2"), ["=LOOKUP(units, \"orc\", \"health\") & \"hp\" & LOOKUP(other, 7, \"hp\")"]);
    let ev = evaluate(&d);
    assert_eq!(grid(&ev, 0), [expected_units]);
    assert_eq!(grid(&ev, 1), [expected_other]);

    // The longer name is a column of its own.
    assert_eq!(rename_column(&mut d, 0, 2, "cap"), Ok(4));
    assert_eq!(cell_text(&d.tables[0], 0, 4), "=health + cap + B1");
    assert_eq!(cell_text(&d.tables[0], 0, 5), "=IF(note = \"hp\", [@health], cap) & \" hp\"");
    assert_eq!(cell_text(&d.tables[0], 0, 7), "=  health * 2  +  cap");
    assert_eq!(cell_text(&d.tables[0], 0, 8), "=LOOKUP(units, \"orc\", \"health\") + LOOKUP(\"units\", name, \"cap\")");
    assert_eq!(rename_column(&mut d, 0, 2, "hp_max"), Ok(4));
    assert_eq!(rename_column(&mut d, 0, 1, "hp"), Ok(8));
    assert_eq!(d, units_doc());

    // Names that are not plain identifiers, or that read as something else, are bracketed.
    for (new_name, same_row, whole, quoted) in [
        ("max hp", "[@max hp]", "[max hp]", "\"max hp\""),
        ("B1", "[@B1]", "[B1]", "\"B1\""),
        ("true", "[@true]", "[true]", "\"true\""),
        ("a]b", "[@a]]b]", "[a]]b]", "\"a]b\""),
        ("q\"x", "[@q\"x]", "[q\"x]", "\"q\"\"x\""),
        ("2nd", "[@2nd]", "[2nd]", "\"2nd\""),
        ("hp max", "[@hp max]", "[hp max]", "\"hp max\""),
        ("vida_máx", "vida_máx", "[vida_máx]", "\"vida_máx\""),
        ("h", "h", "[h]", "\"h\""),
    ] {
        let mut d = units_doc();
        assert_eq!(rename_column(&mut d, 0, 1, new_name), Ok(8), "{new_name}");
        let units = &d.tables[0];
        let bracketed = format!("[@{}]", new_name.replace(']', "]]"));
        // `B1` the cell must not be read as the column `B1`.
        let cell = if new_name == "B1" { "units!B1" } else { "B1" };
        assert_eq!(cell_text(units, 0, 4), format!("={same_row} + hp_max + {cell}"), "{new_name}");
        assert_eq!(cell_text(units, 0, 5), format!("=IF(note = \"hp\", {bracketed}, hp_max) & \" hp\""), "{new_name}");
        assert_eq!(cell_text(units, 0, 6), format!("=SUM({whole}) / COUNT( {whole} )"), "{new_name}");
        assert_eq!(cell_text(units, 0, 7), format!("=  {same_row} * 2  +  hp_max"), "{new_name}");
        assert_eq!(cell_text(units, 0, 8), format!("=LOOKUP(units, \"orc\", {quoted}) + LOOKUP(\"units\", name, \"hp_max\")"), "{new_name}");
        assert_eq!(cell_text(units, 0, 9), format!("=SUM(units!{whole}) + units!{bracketed} + units!B1"), "{new_name}");
        assert_eq!(cell_text(units, 0, 10), "=hp +", "{new_name}");
        assert_eq!(texts(&d, 1, "g1"), [format!("=hp + SUM(units!{whole})")], "{new_name}");
        assert_eq!(texts(&d, 1, "g2"), [format!("=LOOKUP(units, \"orc\", {quoted}) & \"hp\" & LOOKUP(other, 7, \"hp\")")], "{new_name}");
        for formula in d.tables[0].rows[0].values().filter(|v| is_formula(v)).filter_map(Value::as_str).filter(|f| *f != "=hp +") {
            assert!(parse_formula(formula).is_ok(), "{formula}");
        }
        let ev = evaluate(&d);
        assert_eq!(grid(&ev, 0), [expected_units], "{new_name}");
        assert_eq!(grid(&ev, 1), [expected_other], "{new_name}");

        // Renaming back: a plain name restores the document byte for byte; a reference that had
        // to be bracketed keeps its brackets.
        assert_eq!(rename_column(&mut d, 0, 1, "hp"), Ok(8), "{new_name}");
        if same_row.starts_with('[') {
            assert_eq!(cell_text(&d.tables[0], 0, 7), "=  [@hp] * 2  +  hp_max", "{new_name}");
            assert_eq!(cell_text(&d.tables[0], 0, 6), "=SUM([hp]) / COUNT( [hp] )", "{new_name}");
            let ev = evaluate(&d);
            assert_eq!(grid(&ev, 0), [expected_units], "{new_name}");
            assert_eq!(grid(&ev, 1), [expected_other], "{new_name}");
        } else {
            assert_eq!(d, units_doc(), "{new_name}");
        }
    }

    // Refusals leave the document alone.
    assert_eq!(rename_column(&mut d, 0, 1, "hp_max"), Err(EditError::DuplicateName { name: "hp_max".into() }));
    assert_eq!(rename_column(&mut d, 0, 1, "  "), Err(EditError::EmptyName));
    assert_eq!(rename_column(&mut d, 0, 1, ""), Err(EditError::EmptyName));
    assert_eq!(rename_column(&mut d, 0, 11, "x"), Err(EditError::ColumnOutOfRange { col: 11, columns: 11 }));
    assert_eq!(rename_column(&mut d, 2, 0, "x"), Err(EditError::NoSuchTable { table: 2 }));
    assert_eq!(rename_column(&mut d, 0, 1, "hp"), Ok(0));
    assert_eq!(d, units_doc());
}

#[test]
fn renaming_a_table_rewrites_qualifiers_and_lookup_sources() {
    let start = doc(vec![
        table("items", &["name", "price"], &[vec![json!("sword"), json!(10)], vec![json!("potion"), json!(3)]]),
        table(
            "shop",
            &["items", "o1", "o2", "o3"],
            &[vec![
                json!("potion"),
                json!("=LOOKUP(items, items, \"price\")"),
                json!("=items!B1 + SUM(items![price]) + LOOKUP(\"items\", \"sword\", 2)"),
                json!("=\"items!B1\" & 'items'!A1 & items![@name]"),
            ]],
        ),
    ]);
    let expected = ["potion", "3", "33", "items!B1swordsword"];
    assert_eq!(grid(&evaluate(&start), 1), [expected]);

    let mut d = start.clone();
    assert_eq!(rename_table(&mut d, 0, "my goods"), Ok(3));
    assert_eq!(d.tables[0].name, "my goods");
    assert_eq!(texts(&d, 1, "o1"), ["=LOOKUP(\"my goods\", items, \"price\")"]);
    assert_eq!(texts(&d, 1, "o2"), ["='my goods'!B1 + SUM('my goods'![price]) + LOOKUP(\"my goods\", \"sword\", 2)"]);
    assert_eq!(texts(&d, 1, "o3"), ["=\"items!B1\" & 'my goods'!A1 & 'my goods'![@name]"]);
    assert_eq!(grid(&evaluate(&d), 1), [expected]);

    assert_eq!(rename_table(&mut d, 0, "o'brien"), Ok(3));
    assert_eq!(texts(&d, 1, "o2"), ["='o''brien'!B1 + SUM('o''brien'![price]) + LOOKUP(\"o'brien\", \"sword\", 2)"]);
    assert_eq!(grid(&evaluate(&d), 1), [expected]);

    assert_eq!(rename_table(&mut d, 0, "goods"), Ok(3));
    assert_eq!(texts(&d, 1, "o1"), ["=LOOKUP(\"goods\", items, \"price\")"]);
    assert_eq!(texts(&d, 1, "o2"), ["=goods!B1 + SUM(goods![price]) + LOOKUP(\"goods\", \"sword\", 2)"]);
    assert_eq!(texts(&d, 1, "o3"), ["=\"items!B1\" & goods!A1 & goods![@name]"]);
    assert_eq!(grid(&evaluate(&d), 1), [expected]);

    // The column `items` of the shop was never the table: renaming it changes the second argument.
    assert_eq!(rename_column(&mut d, 1, 0, "thing"), Ok(1));
    assert_eq!(texts(&d, 1, "o1"), ["=LOOKUP(\"goods\", thing, \"price\")"]);
    // Renaming a column of the looked-up table reaches the quoted result column.
    assert_eq!(rename_column(&mut d, 0, 1, "cost"), Ok(2));
    assert_eq!(texts(&d, 1, "o1"), ["=LOOKUP(\"goods\", thing, \"cost\")"]);
    assert_eq!(texts(&d, 1, "o2"), ["=goods!B1 + SUM(goods![cost]) + LOOKUP(\"goods\", \"sword\", 2)"]);
    assert_eq!(grid(&evaluate(&d), 1), [expected]);

    assert_eq!(rename_table(&mut d, 0, "shop"), Err(EditError::DuplicateName { name: "shop".into() }));
    assert_eq!(rename_table(&mut d, 0, ""), Err(EditError::EmptyName));
    assert_eq!(rename_table(&mut d, 5, "x"), Err(EditError::NoSuchTable { table: 5 }));
    assert_eq!(rename_table(&mut d, 0, "goods"), Ok(0));
}

#[test]
fn bracket_escapes_and_lowercase_addresses_survive_renames() {
    // A whole column whose name starts with `@` or an apostrophe takes a leading apostrophe.
    let whole = |name: &str| Reference { table: None, target: RefTarget::Column(name.into()) };
    let this_row = |name: &str| Reference { table: None, target: RefTarget::ThisRow(name.into()) };
    for (text, reference) in [("['@x]", whole("@x")), ("[''q]", whole("'q")), ("[@@x]", this_row("@x")), ("[@'q]", this_row("'q")), ("[x'@]", whole("x'@"))] {
        assert_eq!(format_reference(&reference), text);
        assert_eq!(parse_formula(text), Ok(Expr::Ref(reference)), "{text}");
    }
    assert_eq!(parse_formula("=[']").unwrap_err().message, "empty column name in brackets");

    let start = doc(vec![table("t", &["a", "b", "f", "g"], &[vec![json!(2), json!(3), json!("=a + SUM([a]) + [@a]"), json!("=b1*2 + B1")]])]);
    assert_eq!(grid(&evaluate(&start), 0), [["2", "3", "6", "9"]]);
    for (new_name, formula) in [("@at", "=[@@at] + SUM(['@at]) + [@@at]"), ("'q", "=[@'q] + SUM([''q]) + [@'q]")] {
        let mut d = start.clone();
        assert_eq!(rename_column(&mut d, 0, 0, new_name), Ok(1));
        assert_eq!(texts(&d, 0, "f"), [formula]);
        assert_eq!(column(&evaluate(&d), 0, "f"), ["6"]);
    }

    // `b1` is the cell B1 until a column takes that name, in either case.
    let mut d = start.clone();
    assert_eq!(insert_column(&mut d, 0, 4, "b1"), Ok(1));
    assert_eq!(texts(&d, 0, "g"), ["=t!B1*2 + B1"]);
    assert_eq!(column(&evaluate(&d), 0, "g"), ["9"]);
    let mut d = start.clone();
    assert_eq!(rename_column(&mut d, 0, 0, "B1"), Ok(2));
    assert_eq!(texts(&d, 0, "g"), ["=b1*2 + t!B1"]);
    assert_eq!(column(&evaluate(&d), 0, "g"), ["9"]);
}

// ---------------------------------------------------------------------------
// Structural edits keep the values
// ---------------------------------------------------------------------------

/// A sum of a few terms that read literal cells, or formula cells placed before `(row, col)`.
fn random_cell_formula(rng: &mut Rng, t: usize, row: usize, col: usize, rows: usize) -> String {
    let letters = ["A", "B", "C", "D", "E"];
    let literal_cell = |rng: &mut Rng| {
        let (c, r) = (1 + rng.below(2), rng.below(rows));
        format!("{}{}{}{}", *rng.pick(&["", "$"]), letters[c], *rng.pick(&["", "$"]), r + 1)
    };
    let mut out = String::from("=");
    for i in 0..1 + rng.below(3) {
        if i > 0 {
            out.push_str(rng.pick(&[" + ", " - ", "+"]));
        }
        if rng.below(4) == 0 {
            out.push_str(&format!("{}*", 2 + rng.below(3)));
        }
        let term = match rng.below(8) {
            0 => "a".to_owned(),
            1 => "[@b]".to_owned(),
            2 | 3 => literal_cell(rng),
            4 if col == 4 && rng.below(2) == 0 => format!("D{}", row + 1),
            4 if row > 0 => format!("{}{}", letters[3 + rng.below(2)], 1 + rng.below(row)),
            4 => "1".to_owned(),
            // The second table reads any cell of the first; the first only literal cells of the second.
            5 if t == 1 => format!("t0!{}{}", letters[1 + rng.below(4)], 1 + rng.below(rows)),
            5 => format!("t1!{}", literal_cell(rng)),
            6 => (*rng.pick(&["SUM([a])", "SUM(t0![b])", "SUM(t1![a])", "COUNT([b])"])).to_owned(),
            _ => {
                let cell = literal_cell(rng);
                format!("SUM({cell}:{cell})")
            }
        };
        out.push_str(&term);
    }
    out
}

fn tricky_name(rng: &mut Rng, n: usize) -> String {
    match rng.below(6) {
        0 => format!("c{n}"),
        1 => format!("my col {n}"),
        2 => format!("{}{}", *rng.pick(&["B", "C", "D", "E", "b", "aa"]), 1 + rng.below(7)),
        3 => format!("é{n}"),
        4 => (*rng.pick(&["true", "FALSE", "a]b", "x\"y", "@at", "'q", "SUM", "t0", "#REF!"])).to_owned(),
        _ => format!("{n}th"),
    }
}

/// Display text of every tracked cell, keyed by table, row id and original column.
fn tracked_values(d: &CodexDoc, names: &[Vec<String>]) -> BTreeMap<(usize, String, usize), String> {
    let ev = evaluate(d);
    assert!(ev.cycles.is_empty());
    let mut out = BTreeMap::new();
    for (t, table) in ev.tables.iter().enumerate() {
        let id_col = table.column_index(&names[t][0]).unwrap();
        for row in 0..table.row_count {
            let id = table.text(row, id_col);
            if id.is_empty() {
                continue;
            }
            for (k, name) in names[t].iter().enumerate() {
                out.insert((t, id.clone(), k), table.text(row, table.column_index(name).unwrap()));
            }
        }
    }
    out
}

#[test]
fn structural_edits_keep_every_value() {
    let mut rng = Rng(0xC0DE_0001);
    let mut counter = 0;
    let mut edits = [0usize; 6];
    for round in 0..150 {
        let rows = 6;
        let columns = ["id", "a", "b", "f", "g"];
        let mut tables = Vec::new();
        for t in 0..2 {
            let data: Vec<Vec<Value>> = (0..rows)
                .map(|r| {
                    let mut cells = vec![json!(format!("r{r}")), json!(1 + rng.below(9)), json!(1 + rng.below(9))];
                    cells.push(json!(random_cell_formula(&mut rng, t, r, 3, rows)));
                    cells.push(json!(random_cell_formula(&mut rng, t, r, 4, rows)));
                    cells
                })
                .collect();
            tables.push(table(&format!("t{t}"), &columns, &data));
        }
        let mut d = doc(tables);
        let mut names: Vec<Vec<String>> = vec![columns.iter().map(|c| c.to_string()).collect(); 2];
        let baseline = tracked_values(&d, &names);
        assert_eq!(baseline.len(), 2 * rows * columns.len());
        assert!(baseline.values().all(|v| !v.starts_with('#')), "round {round}: {baseline:?}");

        let mut log = Vec::new();
        for _ in 0..12 {
            counter += 1;
            let t = rng.below(2);
            let (row_count, col_count) = (d.tables[t].rows.len(), d.tables[t].columns.len());
            let kind = rng.below(6);
            let done = match kind {
                0 => {
                    let at = rng.below(row_count + 1);
                    log.push(format!("insert row {at} in {t}"));
                    insert_row(&mut d, t, at).is_ok()
                }
                1 => {
                    let (from, to) = (rng.below(row_count), rng.below(row_count));
                    log.push(format!("move row {from} to {to} in {t}"));
                    move_row(&mut d, t, from, to).is_ok()
                }
                2 => {
                    let (at, name) = (rng.below(col_count + 1), tricky_name(&mut rng, counter));
                    log.push(format!("insert column {name:?} at {at} in {t}"));
                    match insert_column(&mut d, t, at, &name) {
                        Ok(_) => true,
                        Err(EditError::DuplicateName { .. }) => false,
                        Err(other) => panic!("{other}"),
                    }
                }
                3 => {
                    let (from, to) = (rng.below(col_count), rng.below(col_count));
                    log.push(format!("move column {from} to {to} in {t}"));
                    move_column(&mut d, t, from, to).is_ok()
                }
                4 => {
                    let (col, name) = (rng.below(col_count), tricky_name(&mut rng, counter));
                    let old = d.tables[t].columns[col].clone();
                    log.push(format!("rename column {old:?} to {name:?} in {t}"));
                    match rename_column(&mut d, t, col, &name) {
                        Ok(_) => {
                            if let Some(k) = names[t].iter().position(|n| *n == old) {
                                names[t][k] = name;
                            }
                            true
                        }
                        Err(EditError::DuplicateName { .. }) => false,
                        Err(other) => panic!("{other}"),
                    }
                }
                _ => {
                    let name = match rng.below(4) {
                        0 => format!("tab{counter}"),
                        1 => format!("my tab {counter}"),
                        2 => format!("o'k {counter}"),
                        _ => format!("B{counter}"),
                    };
                    log.push(format!("rename table {t} to {name:?}"));
                    rename_table(&mut d, t, &name).is_ok()
                }
            };
            edits[kind] += usize::from(done);
            for table in &d.tables {
                for formula in table.rows.iter().flat_map(|row| row.values()).filter(|v| is_formula(v)).filter_map(Value::as_str) {
                    assert!(parse_formula(formula).is_ok(), "round {round}: {formula} after {log:?}");
                }
            }
            assert_eq!(tracked_values(&d, &names), baseline, "round {round}: {log:?}");
        }
    }
    assert!(edits.iter().all(|n| *n > 100), "{edits:?}");
}

// ---------------------------------------------------------------------------
// Sort, fill, statistics
// ---------------------------------------------------------------------------

#[test]
fn sorting_puts_numbers_before_text_and_is_stable() {
    let start = doc(vec![table(
        "s",
        &["k", "tag"],
        &[
            vec![json!(3), json!("a")],
            vec![json!("pear"), json!("b")],
            vec![json!(1), json!("c")],
            vec![json!(true), json!("d")],
            vec![Value::Null, json!("e")],
            vec![json!("Apple"), json!("f")],
            vec![json!("=1/0"), json!("g")],
            vec![json!(2), json!("h")],
            vec![json!("apple"), json!("i")],
            vec![json!(false), json!("j")],
            vec![json!(1), json!("k")],
            vec![json!("=1+1"), json!("l")],
            vec![json!(-0.5), json!("m")],
            vec![json!("Zebra"), json!("n")],
            vec![json!("10"), json!("o")],
        ],
    )]);
    let ev = evaluate(&start);
    let ascending = [12, 2, 10, 7, 11, 0, 14, 5, 8, 1, 13, 9, 3, 6, 4];
    let descending = [0, 7, 11, 2, 10, 12, 13, 1, 5, 8, 14, 3, 9, 6, 4];
    assert_eq!(sort_order(&ev.tables[0], 0, SortDirection::Ascending), ascending);
    assert_eq!(sort_order(&ev.tables[0], 0, SortDirection::Descending), descending);
    // A column where every key is equal keeps its order in both directions.
    let same = evaluate(&doc(vec![table("s", &["k"], &[vec![json!(1)], vec![json!(1)], vec![json!(1)]])]));
    assert_eq!(sort_order(&same.tables[0], 0, SortDirection::Descending), [0, 1, 2]);
    assert_eq!(sort_order(&same.tables[0], 5, SortDirection::Ascending), [0, 1, 2]);

    let mut d = start.clone();
    assert_eq!(sort_rows(&mut d, 0, 0, SortDirection::Ascending).unwrap(), ascending);
    assert_eq!(texts(&d, 0, "tag").concat(), "mckhlaofibnjdge");
    assert_eq!(texts(&d, 0, "k"), ["-0.5", "1", "1", "2", "=1+1", "3", "'10", "Apple", "apple", "pear", "Zebra", "FALSE", "TRUE", "=1/0", ""]);
    // Sorting sorted rows changes nothing.
    assert_eq!(sort_rows(&mut d, 0, 0, SortDirection::Ascending).unwrap(), (0..15).collect::<Vec<_>>());
    assert_eq!(texts(&d, 0, "tag").concat(), "mckhlaofibnjdge");

    let mut d = start.clone();
    assert_eq!(sort_rows(&mut d, 0, 0, SortDirection::Descending).unwrap(), descending);
    assert_eq!(texts(&d, 0, "tag").concat(), "ahlckmnbfiodjge");
    // By the text column, descending.
    assert_eq!(sort_rows(&mut d, 0, 1, SortDirection::Descending).unwrap().len(), 15);
    assert_eq!(texts(&d, 0, "tag").concat(), "onmlkjihgfedcba");

    assert_eq!(sort_rows(&mut d, 0, 2, SortDirection::Ascending), Err(EditError::ColumnOutOfRange { col: 2, columns: 2 }));
    assert_eq!(sort_rows(&mut d, 3, 0, SortDirection::Ascending), Err(EditError::NoSuchTable { table: 3 }));
}

#[test]
fn sorting_by_a_formula_column_keeps_relative_references() {
    let start = doc(vec![table(
        "p",
        &["n", "dbl", "prev"],
        &[
            vec![json!(5), json!("=A1*2"), json!("=n")],
            vec![json!(2), json!("=A2*2"), json!("=A1")],
            vec![json!(9), json!("=A3*2"), json!("=A2")],
            vec![json!(1), json!("=A4*2"), json!("=$A$1")],
        ],
    )]);
    assert_eq!(column(&evaluate(&start), 0, "dbl"), ["10", "4", "18", "2"]);

    let mut d = start.clone();
    assert_eq!(sort_rows(&mut d, 0, 1, SortDirection::Ascending).unwrap(), [3, 1, 0, 2]);
    assert_eq!(texts(&d, 0, "n"), ["1", "2", "5", "9"]);
    assert_eq!(texts(&d, 0, "dbl"), ["=A1*2", "=A2*2", "=A3*2", "=A4*2"]);
    assert_eq!(texts(&d, 0, "prev"), ["=$A$1", "=A1", "=n", "=A3"]);
    let ev = evaluate(&d);
    assert_eq!(column(&ev, 0, "dbl"), ["2", "4", "10", "18"]);
    assert_eq!(column(&ev, 0, "prev"), ["1", "1", "5", "5"]);

    // A reference to the row above has nothing above the first row.
    let mut d = start.clone();
    assert_eq!(sort_rows(&mut d, 0, 1, SortDirection::Descending).unwrap(), [2, 0, 1, 3]);
    assert_eq!(texts(&d, 0, "dbl"), ["=A1*2", "=A2*2", "=A3*2", "=A4*2"]);
    assert_eq!(texts(&d, 0, "prev"), ["=#REF!", "=n", "=A2", "=$A$1"]);
    let ev = evaluate(&d);
    assert_eq!(column(&ev, 0, "dbl"), ["18", "10", "4", "2"]);
    assert_eq!(column(&ev, 0, "prev"), ["#REF!", "5", "5", "9"]);
}

#[test]
fn fill_down_and_shifted_formulas() {
    let mut t = table(
        "t",
        &["a", "b", "c"],
        &[
            vec![json!(1), json!("=A1*2"), json!("=$A$1+a+B$1")],
            vec![json!(2), Value::Null, json!("old")],
            vec![json!(3), Value::Null, Value::Null],
            vec![json!(4), json!(99), Value::Null],
        ],
    );
    assert_eq!(fill_down(&mut t, 0, 1, 3, 2), Ok(6));
    let d = doc(vec![t.clone()]);
    assert_eq!(texts(&d, 0, "b"), ["=A1*2", "=A2*2", "=A3*2", "=A4*2"]);
    assert_eq!(texts(&d, 0, "c"), ["=$A$1+a+B$1"; 4]);
    let ev = evaluate(&d);
    assert_eq!(column(&ev, 0, "b"), ["2", "4", "6", "8"]);
    assert_eq!(column(&ev, 0, "c"), ["4", "5", "6", "7"]);
    assert_eq!(fill_down(&mut t, 0, 1, 3, 2), Ok(0));
    // A literal is copied; an empty cell empties the cells below; one row fills nothing.
    assert_eq!(fill_down(&mut t, 1, 0, 2, 0), Ok(1));
    assert_eq!(texts(&doc(vec![t.clone()]), 0, "a"), ["1", "2", "2", "4"]);
    assert_eq!(set_cell(&mut t, 2, 1, Value::Null), Ok(true));
    assert_eq!(fill_down(&mut t, 2, 1, 3, 1), Ok(1));
    assert_eq!(texts(&doc(vec![t.clone()]), 0, "b"), ["=A1*2", "=A2*2", "", ""]);
    assert_eq!(fill_down(&mut t, 3, 0, 3, 2), Ok(0));
    assert_eq!(fill_down(&mut t, 2, 0, 1, 0), Err(EditError::RowOutOfRange { row: 2, rows: 4 }));
    assert_eq!(fill_down(&mut t, 0, 0, 4, 0), Err(EditError::RowOutOfRange { row: 4, rows: 4 }));
    assert_eq!(fill_down(&mut t, 0, 2, 1, 3), Err(EditError::ColumnOutOfRange { col: 3, columns: 3 }));
    assert_eq!(fill_down(&mut t, 0, 2, 1, 1), Err(EditError::ColumnOutOfRange { col: 2, columns: 3 }));

    let cases = [
        ("=A1+B2", 1, 1, "=B2+C3"),
        ("=$A1+A$1+$A$1", 2, 3, "=$A3+D$1+$A$1"),
        ("=SUM(A1:B2)", 1, 0, "=SUM(A2:B3)"),
        ("=SUM($A$1:B2)", 1, 1, "=SUM($A$1:C3)"),
        ("=A1", -1, 0, "=#REF!"),
        ("=B2", -1, -1, "=A1"),
        ("=SUM(A1:B2)", 0, -1, "=SUM(#REF!)"),
        ("=a + [@b] + SUM([c]) + t![a]", 5, 5, "=a + [@b] + SUM([c]) + t![a]"),
        ("=x!A1 + 'my t'!B2", 1, 1, "=x!B2 + 'my t'!C3"),
        ("=\"A1\" & A1", 1, 0, "=\"A1\" & A2"),
        ("=  A1 *2", 0, 2, "=  C1 *2"),
        ("=A1 +", 1, 1, "=A1 +"),
        ("=A1", 0, 0, "=A1"),
        ("=LOOKUP(t, A1, \"a\")", 2, 0, "=LOOKUP(t, A3, \"a\")"),
        ("=zz9", 1, 1, "=AAA10"),
    ];
    for (formula, d_rows, d_cols, expected) in cases {
        assert_eq!(shift_formula(&t, formula, d_rows, d_cols), expected, "{formula} by {d_rows},{d_cols}");
    }
}

#[test]
fn statistics_of_columns_and_selections() {
    let d = doc(vec![table(
        "t",
        &["v", "w"],
        &[
            vec![json!(4), json!(1)],
            vec![json!("x"), json!(2)],
            vec![json!(true), Value::Null],
            vec![Value::Null, json!("=1/0")],
            vec![json!("=1/0"), json!(-3)],
            vec![json!(6), json!("y")],
            vec![json!("=2*4"), json!(0.5)],
        ],
    )]);
    let ev = evaluate(&d);
    let t = &ev.tables[0];
    assert_eq!(column_stats(t, 0), ColumnStats { count: 3, filled: 6, errors: 1, sum: 18.0, min: Some(4.0), max: Some(8.0), average: Some(6.0) });
    assert_eq!(column_stats(t, 1), ColumnStats { count: 4, filled: 6, errors: 1, sum: 0.5, min: Some(-3.0), max: Some(2.0), average: Some(0.125) });
    assert_eq!(selection_stats(t, 0, 0, 1, 1), ColumnStats { count: 3, filled: 4, errors: 0, sum: 7.0, min: Some(1.0), max: Some(4.0), average: Some(7.0 / 3.0) });
    assert_eq!(selection_stats(t, 5, 0, 99, 99), ColumnStats { count: 3, filled: 4, errors: 0, sum: 14.5, min: Some(0.5), max: Some(8.0), average: Some(14.5 / 3.0) });
    assert_eq!(selection_stats(t, 2, 0, 3, 0), ColumnStats { count: 0, filled: 1, errors: 0, sum: 0.0, min: None, max: None, average: None });
    assert_eq!(selection_stats(t, 3, 0, 3, 0), ColumnStats::default());
    assert_eq!(selection_stats(t, 9, 0, 12, 1), ColumnStats::default());
    assert_eq!(selection_stats(t, 3, 0, 1, 1), ColumnStats::default());
    assert_eq!(column_stats(t, 2), ColumnStats::default());
    let empty = evaluate(&doc(vec![table("e", &["a"], &[]), table("none", &[], &[])]));
    assert_eq!(column_stats(&empty.tables[0], 0), ColumnStats::default());
    assert_eq!(column_stats(&empty.tables[1], 0), ColumnStats::default());
}

// ---------------------------------------------------------------------------
// CSV, TSV and the clipboard
// ---------------------------------------------------------------------------

fn records(rows: &[&[&str]]) -> Vec<Vec<String>> {
    rows.iter().map(|row| row.iter().map(|f| f.to_string()).collect()).collect()
}

#[test]
fn delimited_text_is_parsed_byte_for_byte() {
    let cases: &[(&str, char, &[&[&str]])] = &[
        ("a,b,c\n1,2,3\n", ',', &[&["a", "b", "c"], &["1", "2", "3"]]),
        ("a,b,c\n1,2,3", ',', &[&["a", "b", "c"], &["1", "2", "3"]]),
        ("a,b\r\n1,2\r\n", ',', &[&["a", "b"], &["1", "2"]]),
        ("a,b\r1,2\r", ',', &[&["a", "b"], &["1", "2"]]),
        ("\u{feff}a,b\n", ',', &[&["a", "b"]]),
        ("\"x,y\",\"line1\nline2\",\"say \"\"hi\"\"\"\n", ',', &[&["x,y", "line1\nline2", "say \"hi\""]]),
        ("\"a\r\nb\",c\r\n", ',', &[&["a\r\nb", "c"]]),
        ("a,,c\n,,\n", ',', &[&["a", "", "c"], &["", "", ""]]),
        ("a\n\nb\n", ',', &[&["a"], &[""], &["b"]]),
        ("", ',', &[]),
        ("\u{feff}", ',', &[]),
        ("\n", ',', &[&[""]]),
        ("\r\n\r\n", ',', &[&[""], &[""]]),
        ("a,b,c\n1\n1,2,3,4\n", ',', &[&["a", "b", "c"], &["1"], &["1", "2", "3", "4"]]),
        ("a\"b,c", ',', &[&["a\"b", "c"]]),
        ("\"ab\"cd,e", ',', &[&["abcd", "e"]]),
        ("\"abc", ',', &[&["abc"]]),
        ("\"a,b\nc", ',', &[&["a,b\nc"]]),
        ("\"\"", ',', &[&[""]]),
        ("\"\",\"\"\n", ',', &[&["", ""]]),
        ("a,b,", ',', &[&["a", "b", ""]]),
        ("a,b,\n", ',', &[&["a", "b", ""]]),
        (" \"a\" ,b", ',', &[&[" \"a\" ", "b"]]),
        ("\"a\"\"\"", ',', &[&["a\""]]),
        ("\"\"\"\"", ',', &[&["\""]]),
        ("a;b;c\n1,5;2;3", ';', &[&["a", "b", "c"], &["1,5", "2", "3"]]),
        ("a\tb\n\"x\ty\"\tz", '\t', &[&["a", "b"], &["x\ty", "z"]]),
        ("ação,é\n", ',', &[&["ação", "é"]]),
        ("a, b ,c", ',', &[&["a", " b ", "c"]]),
        (",", ',', &[&["", ""]]),
        ("x\n ", ',', &[&["x"], &[" "]]),
        ("a,b\n\"c\nd\"\"e\",\"f,g\"\r\n\"\",h", ',', &[&["a", "b"], &["c\nd\"e", "f,g"], &["", "h"]]),
    ];
    for (text, delimiter, expected) in cases {
        assert_eq!(parse_delimited(text, *delimiter), records(expected), "{text:?}");
    }
}

#[test]
fn the_delimiter_is_detected() {
    let cases = [
        ("a,b,c\n1,2,3", ','),
        ("a;b;c\n1;2;3", ';'),
        ("a\tb\tc\n1\t2\t3", '\t'),
        ("nome;preço\ncafé;1,50\nchá;2,75", ';'),
        ("\"a,b\";\"c,d\"\n\"e,f\";\"g\"", ';'),
        ("abc", ','),
        ("", ','),
        ("a,b;c\n1,2;3", ','),
        ("a,b\tc\td\n1,2\t3\t4", '\t'),
        ("h1\th2\n\n1,5\t2\n", '\t'),
        ("\u{feff}a;b\n1;2", ';'),
        ("name;note\nx;\"a, b, c, d\"\ny;\"e, f\"", ';'),
        ("a,b\n\"multi\nline;;;;\",2\n", ','),
        ("a;b;c\r\n1;2;3\r\n", ';'),
    ];
    for (text, expected) in cases {
        assert_eq!(detect_delimiter(text), expected, "{text:?}");
    }
}

#[test]
fn delimited_text_is_written_and_read_back() {
    let sample = records(&[&["a", "b,c", "d\"e"], &["x\ny", "", " z "], &["\r", ";", "\t"]]);
    assert_eq!(write_delimited(&sample, ',', "\r\n"), "a,\"b,c\",\"d\"\"e\"\r\n\"x\ny\",, z \r\n\"\r\",;,\t\r\n");
    assert_eq!(write_delimited(&sample, ';', "\n"), "a;b,c;\"d\"\"e\"\n\"x\ny\";; z \n\"\r\";\";\";\t\n");
    assert_eq!(write_delimited(&sample, '\t', "\n"), "a\tb,c\t\"d\"\"e\"\n\"x\ny\"\t\t z \n\"\r\"\t;\t\"\t\"\n");
    assert_eq!(write_delimited(&[], ',', "\n"), "");
    assert_eq!(write_delimited(&records(&[&[""]]), ',', "\n"), "\n");

    let pieces = ["a", ",", ";", "\t", "\"", "\n", "\r", " ", "é", "\r\n", ""];
    let mut rng = Rng(0xC5F_0001);
    for _ in 0..500 {
        let records: Vec<Vec<String>> = (0..1 + rng.below(4)).map(|_| (0..1 + rng.below(4)).map(|_| (0..rng.below(5)).map(|_| *rng.pick(&pieces)).collect()).collect()).collect();
        for delimiter in [',', ';', '\t'] {
            for ending in ["\n", "\r\n", "\r"] {
                let text = write_delimited(&records, delimiter, ending);
                assert_eq!(parse_delimited(&text, delimiter), records, "{text:?}");
            }
        }
    }
}

#[test]
fn tables_are_imported_from_and_exported_to_csv() {
    let text = "\u{feff}name;price;qty;total;;name\r\nsword;10;2;=price*qty;x;y\r\n\r\nshield;15.5;;\"=[@price]*2\";\r\n\"potion, small\";abc;TRUE;;;;extra\r\n";
    let t = table_from_csv("items", text);
    let expected = table(
        "items",
        &["name", "price", "qty", "total", "column_5", "name_2", "column_7"],
        &[
            vec![json!("sword"), json!(10), json!(2), json!("=price*qty"), json!("x"), json!("y"), Value::Null],
            vec![json!("shield"), json!(15.5), Value::Null, json!("=[@price]*2"), Value::Null, Value::Null, Value::Null],
            vec![json!("potion, small"), json!("abc"), json!(true), Value::Null, Value::Null, Value::Null, json!("extra")],
        ],
    );
    assert_eq!(t, expected);

    let csv = "name,price,qty,total,column_5,name_2,column_7\nsword,10,2,=price*qty,x,y,\nshield,15.5,,=[@price]*2,,,\n\"potion, small\",abc,true,,,,extra\n";
    assert_eq!(table_to_csv(&t, ','), csv);
    // The same bytes as the exporter of `bridge.rs`, which can delegate to this one.
    assert_eq!(t.to_csv(), csv);
    assert_eq!(table_from_csv("items", csv), t);
    assert_eq!(table_from_delimited("items", csv, ','), t);
    let semicolons = "name;price;qty;total;column_5;name_2;column_7\nsword;10;2;=price*qty;x;y;\nshield;15.5;;=[@price]*2;;;\npotion, small;abc;true;;;;extra\n";
    assert_eq!(table_to_csv(&t, ';'), semicolons);
    assert_eq!(table_from_csv("items", semicolons), t);
    let tabs = table_to_csv(&t, '\t');
    assert_eq!(tabs, semicolons.replace(';', "\t"));
    assert_eq!(table_from_csv("items", &tabs), t);

    let ev = evaluate(&doc(vec![t]));
    assert_eq!(values_to_csv(&ev.tables[0], ';'), "name;price;qty;total;column_5;name_2;column_7\nsword;10;2;20;x;y;\nshield;15.5;;31;;;\npotion, small;abc;TRUE;;;;extra\n");
    assert_eq!(values_to_csv(&ev.tables[0], ',').lines().last(), Some("\"potion, small\",abc,TRUE,,,,extra"));

    // Headers, types and odd shapes.
    assert_eq!(table_from_csv("t", ""), table("t", &[], &[]));
    assert_eq!(table_from_csv("t", "a,b"), table("t", &["a", "b"], &[]));
    assert_eq!(table_from_csv("t", " a , b \n1,2\n"), table("t", &["a", "b"], &[vec![json!(1), json!(2)]]));
    assert_eq!(table_from_csv("t", "a,a,a_2,\n1,2,3,4\n"), table("t", &["a", "a_2", "a_2_2", "column_4"], &[vec![json!(1), json!(2), json!(3), json!(4)]]));
    assert_eq!(table_from_csv("t", "a\n\n1\n\n\n2\n"), table("t", &["a"], &[vec![json!(1)], vec![json!(2)]]));
    assert_eq!(table_from_csv("t", "a,b\n,\n1,2\n"), table("t", &["a", "b"], &[vec![], vec![json!(1), json!(2)]]));
    assert_eq!(table_from_delimited("t", "a,b;c\n1,2;3\n", ';'), table("t", &["a,b", "c"], &[vec![json!("1,2"), json!(3)]]));
    let typed = table_from_csv("t", "v\n007\n 12 \n1e3\n-2.50\n'12\ntrue\nFalse\n =a\nx y\n\"\"\"q\"\"\"\n");
    let values: Vec<Value> = typed.rows.iter().map(|row| row["v"].clone()).collect();
    assert_eq!(values, [json!(7), json!(12), json!(1000), json!(-2.5), json!("'12"), json!(true), json!(false), json!(" =a"), json!("x y"), json!("\"q\"")]);

    // Text with line breaks, quotes and delimiters survives a round trip in every dialect.
    let tricky = table(
        "t",
        &["text, with comma", "n"],
        &[vec![json!("line1\nline2"), json!(1)], vec![json!("say \"hi\""), json!(-2.5)], vec![json!("a;b\tc"), Value::Null], vec![json!(" padded "), json!(false)], vec![json!("=n & \",\""), json!(0)]],
    );
    assert_eq!(table_to_csv(&tricky, ','), "\"text, with comma\",n\n\"line1\nline2\",1\n\"say \"\"hi\"\"\",-2.5\na;b\tc,\n padded ,false\n\"=n & \"\",\"\"\",0\n");
    for delimiter in [',', ';', '\t'] {
        assert_eq!(table_from_delimited("t", &table_to_csv(&tricky, delimiter), delimiter), tricky, "{delimiter:?}");
    }
    assert_eq!(tricky.to_csv(), table_to_csv(&tricky, ','));
    let empty = table("t", &[], &[vec![], vec![]]);
    assert_eq!(empty.to_csv(), table_to_csv(&empty, ','));
}

#[test]
fn clipboard_text_is_pasted_and_copied() {
    let mut t = table("p", &["a", "b", "c"], &[vec![json!(1), json!("x"), Value::Null], vec![json!(2), json!("y"), json!("=a*2")]]);
    let result = paste_grid(&mut t, 1, 1, "10\t=a+b\textra\n\tTRUE\n'007\thello world").unwrap();
    assert_eq!(result, PasteResult { rows: 3, cols: 3, cells_changed: 5, rows_added: 2, cols_clipped: 1 });
    let expected = table(
        "p",
        &["a", "b", "c"],
        &[
            vec![json!(1), json!("x"), Value::Null],
            vec![json!(2), json!(10), json!("=a+b")],
            vec![Value::Null, Value::Null, json!(true)],
            vec![Value::Null, json!("007"), json!("hello world")],
        ],
    );
    assert_eq!(t, expected);

    let copied = copy_grid(&t, 0, 0, 4, 3);
    assert_eq!(copied, "1\tx\t\n2\t10\t=a+b\n\t\tTRUE\n\t'007\thello world");
    let mut fresh = table("p", &["a", "b", "c"], &[]);
    assert_eq!(paste_grid(&mut fresh, 0, 0, &copied), Ok(PasteResult { rows: 4, cols: 3, cells_changed: 8, rows_added: 4, cols_clipped: 0 }));
    assert_eq!(fresh, t);
    // Pasting the same block again changes nothing.
    assert_eq!(paste_grid(&mut fresh, 0, 0, &copied), Ok(PasteResult { rows: 4, cols: 3, cells_changed: 0, rows_added: 0, cols_clipped: 0 }));

    let ev = evaluate(&doc(vec![t.clone()]));
    assert_eq!(copy_values(&ev.tables[0], 0, 0, 4, 3), "1\tx\t\n2\t10\t12\n\t\tTRUE\n\t007\thello world");
    assert_eq!(copy_values(&ev.tables[0], 1, 2, 1, 1), "12");
    assert_eq!(copy_values(&ev.tables[0], 4, 0, 1, 1), "");

    // Blocks are clipped to the table.
    assert_eq!(copy_grid(&t, 3, 2, 10, 10), "hello world");
    assert_eq!(copy_grid(&t, 1, 1, 1, 2), "10\t=a+b");
    assert_eq!(copy_grid(&t, 9, 0, 1, 1), "");
    assert_eq!(copy_grid(&t, 0, 0, 0, 5), "");
    assert_eq!(copy_grid(&t, 0, 3, 2, 2), "");
    assert_eq!(copy_grid(&t, usize::MAX, usize::MAX, usize::MAX, usize::MAX), "");

    // Empty fields empty their cells; Windows line ends; nothing to paste; refusals.
    assert_eq!(paste_grid(&mut t, 0, 0, "\t\t"), Ok(PasteResult { rows: 1, cols: 3, cells_changed: 2, rows_added: 0, cols_clipped: 0 }));
    assert!(t.rows[0].is_empty());
    assert_eq!(paste_grid(&mut t, 4, 0, "1\t2\r\n3\t4\r\n"), Ok(PasteResult { rows: 2, cols: 2, cells_changed: 4, rows_added: 2, cols_clipped: 0 }));
    assert_eq!(copy_grid(&t, 4, 0, 2, 3), "1\t2\t\n3\t4\t");
    assert_eq!(paste_grid(&mut t, 0, 0, ""), Ok(PasteResult::default()));
    assert_eq!(paste_grid(&mut t, 0, 2, "a\tb\tc\td"), Ok(PasteResult { rows: 1, cols: 4, cells_changed: 1, rows_added: 0, cols_clipped: 3 }));
    assert_eq!(paste_grid(&mut t, 7, 0, "x"), Err(EditError::RowOutOfRange { row: 7, rows: 6 }));
    assert_eq!(paste_grid(&mut t, 0, 3, "x"), Err(EditError::ColumnOutOfRange { col: 3, columns: 3 }));
    assert_eq!(t.rows.len(), 6);

    // Fields with tabs, line breaks or a leading quote are quoted.
    let q = table("q", &["a", "b"], &[vec![json!("line1\nline2"), json!("\"quoted\" start")], vec![json!("tab\there"), json!("mid \"q\" ok")]]);
    let copied = copy_grid(&q, 0, 0, 2, 2);
    assert_eq!(copied, "\"line1\nline2\"\t\"\"\"quoted\"\" start\"\n\"tab\there\"\tmid \"q\" ok");
    let mut fresh = table("q", &["a", "b"], &[]);
    paste_grid(&mut fresh, 0, 0, &copied).unwrap();
    assert_eq!(fresh, q);

    // A block copied in one place and pasted in another: relative references move with it.
    let mut m = table("m", &["a", "b", "c"], &[vec![json!(1), json!("=A1*2"), json!("=$A$1+a+B$1")], vec![json!(5)], vec![json!(7)]]);
    let block = copy_grid(&m, 0, 1, 1, 2);
    assert_eq!(block, "=A1*2\t=$A$1+a+B$1");
    assert_eq!(shift_grid(&m, &block, 2, 0), "=A3*2\t=$A$1+a+B$1");
    assert_eq!(shift_grid(&m, &block, 1, 1), "=B2*2\t=$A$1+a+C$1");
    assert_eq!(shift_grid(&m, &block, 0, -1), "=#REF!*2\t=$A$1+a+A$1");
    assert_eq!(shift_grid(&m, "\"x\ty\"\t'=A1\t=A1\n12\t\t=SUM(A1:B2)\n", 1, 0), "\"x\ty\"\t'=A1\t=A2\n12\t\t=SUM(A2:B3)");
    assert_eq!(shift_grid(&m, "", 3, 3), "");
    let shifted = shift_grid(&m, &block, 2, 0);
    paste_grid(&mut m, 2, 1, &shifted).unwrap();
    assert_eq!(grid(&evaluate(&doc(vec![m])), 0), [["1", "2", "4"], ["5", "", ""], ["7", "14", "10"]]);

    // A last row that is one empty cell keeps its line.
    let one = table("o", &["a"], &[vec![json!("x")], vec![Value::Null]]);
    assert_eq!(copy_grid(&one, 0, 0, 2, 1), "x\n\n");
    assert_eq!(copy_grid(&one, 1, 0, 1, 1), "\n");
    assert_eq!(copy_grid(&one, 0, 0, 1, 1), "x");
    let mut fresh = table("o", &["a"], &[]);
    assert_eq!(paste_grid(&mut fresh, 0, 0, "x\n\n"), Ok(PasteResult { rows: 2, cols: 1, cells_changed: 1, rows_added: 2, cols_clipped: 0 }));
    assert_eq!(fresh, one);
}

#[test]
fn copying_then_pasting_restores_any_block() {
    let pieces = ["a", "\t", "\n", "\"", "'", "=", " ", "1", "é", "\r", "true", "-", "."];
    let mut rng = Rng(0x9A57E);
    for round in 0..400 {
        let columns: Vec<String> = (0..1 + rng.below(3)).map(|c| format!("c{c}")).collect();
        let names: Vec<&str> = columns.iter().map(String::as_str).collect();
        let rows: Vec<Vec<Value>> = (0..rng.below(5))
            .map(|_| {
                (0..columns.len())
                    .map(|_| match rng.below(6) {
                        0 => Value::Null,
                        1 => json!(rng.below(2000) as i64 - 1000),
                        2 => json!(rng.below(100) as f64 + 0.5),
                        3 => json!(rng.below(2) == 0),
                        _ => Value::String((0..rng.below(5)).map(|_| *rng.pick(&pieces)).collect()),
                    })
                    .collect()
            })
            .collect();
        let source = table("t", &names, &rows);
        let copied = copy_grid(&source, 0, 0, source.rows.len(), columns.len());
        let mut pasted = table("t", &names, &[]);
        let result = paste_grid(&mut pasted, 0, 0, &copied).unwrap();
        assert_eq!(pasted, source, "round {round}: {copied:?}");
        assert_eq!((result.rows, result.rows_added, result.cols_clipped), (source.rows.len(), source.rows.len(), 0), "round {round}: {copied:?}");

        // A block inside a larger table goes back to where it came from.
        if source.rows.len() >= 2 && columns.len() >= 2 {
            let block = copy_grid(&source, 1, 1, source.rows.len() - 1, columns.len() - 1);
            let mut target = source.clone();
            for row in 1..target.rows.len() {
                for col in 1..columns.len() {
                    set_cell(&mut target, row, col, json!("overwritten")).unwrap();
                }
            }
            paste_grid(&mut target, 1, 1, &block).unwrap();
            assert_eq!(target, source, "round {round}: {block:?}");
        }
    }
}

// ---------------------------------------------------------------------------
// Odd documents
// ---------------------------------------------------------------------------

#[test]
fn editing_odd_documents_never_panics() {
    let column_names = ["hp", "hp", "", " ", "B2", "max hp", "true", "a]b", "@x", "'q", "items", "#REF!", "é", "A1"];
    let table_names = ["items", "items", "my table", "", "o'brien", "TRUE", "t2", "B2"];
    let garbage = ["=", "=(", "=1+", "=[", "='", "=#", "=hp +", "==1", "=A1:B", "=SUM(", "=\"x", "=items!", "=[@]", "=1 2", "=$", "=B2:", "=A1", "=SUM(A1:Z99)", "=[hp]", "=items!A1"];
    let mut rng = Rng(0xBAD_D0C5);
    let mut applied = 0;
    for round in 0..300 {
        let mut tables = Vec::new();
        for _ in 0..1 + rng.below(3) {
            let columns: Vec<String> = (0..rng.below(5)).map(|_| rng.pick(&column_names).to_string()).collect();
            let mut keys = columns.clone();
            keys.push("orphan".to_owned());
            let rows = (0..rng.below(5))
                .map(|_| {
                    let mut row = BTreeMap::new();
                    for key in &keys {
                        let value = match rng.below(7) {
                            0 => continue,
                            1 => json!(rng.below(100)),
                            2 => json!(format!("={}", format_expr(&random_expr(&mut rng, 3)))),
                            3 => json!(*rng.pick(&garbage)),
                            4 => Value::Null,
                            5 => json!({"nested": [1, 2]}),
                            _ => json!("text"),
                        };
                        row.insert(key.clone(), value);
                    }
                    row
                })
                .collect();
            tables.push(CodexTable { name: rng.pick(&table_names).to_string(), columns, rows });
        }
        let mut d = doc(tables);
        for step in 0..10 {
            let t = rng.below(d.tables.len() + 1);
            let (rows, cols) = d.tables.get(t).map_or((0, 0), |table| (table.rows.len(), table.columns.len()));
            let (r, c, r2, c2) = (rng.below(rows + 2), rng.below(cols + 2), rng.below(rows + 2), rng.below(cols + 2));
            let name = rng.pick(&column_names).to_string();
            let typed = if rng.below(2) == 0 { rng.pick(&garbage).to_string() } else { format!("={}", format_expr(&random_expr(&mut rng, 3))) };
            let direction = if rng.below(2) == 0 { SortDirection::Ascending } else { SortDirection::Descending };
            let outcome = match rng.below(14) {
                0 => insert_row(&mut d, t, r).map(|_| ()),
                1 => delete_row(&mut d, t, r).map(|_| ()),
                2 => duplicate_row(&mut d, t, r).map(|_| ()),
                3 => move_row(&mut d, t, r, r2).map(|_| ()),
                4 => insert_column(&mut d, t, c, &name).map(|_| ()),
                5 => delete_column(&mut d, t, c).map(|_| ()),
                6 => rename_column(&mut d, t, c, &name).map(|_| ()),
                7 => move_column(&mut d, t, c, c2).map(|_| ()),
                8 => rename_table(&mut d, t, rng.pick(&table_names)).map(|_| ()),
                9 => sort_rows(&mut d, t, c, direction).map(|_| ()),
                kind => match d.tables.get_mut(t) {
                    None => Err(EditError::NoSuchTable { table: t }),
                    Some(table) => match kind {
                        10 => fill_down(table, r, c, r2, c2).map(|_| ()),
                        11 => paste_grid(table, r, c, "1\t=A1\n\"x\ny\"\t\t\n'=\ttrue").map(|_| ()),
                        12 => set_cell_input(table, r, c, &typed).map(|_| ()),
                        _ => {
                            let csv = table_to_csv(table, ',');
                            let again = table_from_csv(&table.name, &csv);
                            assert!(again.rows.len() <= table.rows.len(), "round {round} step {step}: {csv:?}");
                            let _ = shift_formula(table, &typed, r as i64 - 1, c as i64 - 1);
                            Ok(())
                        }
                    },
                },
            };
            applied += usize::from(outcome.is_ok());

            let ev = evaluate(&d);
            assert_eq!(ev.tables.len(), d.tables.len());
            for (table, values) in d.tables.iter().zip(&ev.tables) {
                assert_eq!((values.row_count, values.col_count()), (table.rows.len(), table.columns.len()), "round {round} step {step}");
                for row in 0..values.row_count {
                    for col in 0..values.col_count() {
                        let shown = values.text(row, col);
                        assert!(!shown.contains("NaN") && !shown.contains("inf"), "round {round} step {step}: {shown}");
                        let _ = cell_text(table, row, col);
                    }
                }
                let _ = column_stats(values, 0);
                let _ = selection_stats(values, 0, 0, usize::MAX, usize::MAX);
                let _ = copy_grid(table, 0, 0, usize::MAX, usize::MAX);
                let _ = copy_values(values, 0, 0, usize::MAX, usize::MAX);
                let _ = values_to_csv(values, ';');
                assert_eq!(sort_order(values, 0, SortDirection::Descending).len(), values.row_count);
            }
            for cell in &ev.cycles {
                assert_eq!(ev.value(cell.table, cell.row, cell.col), &CellValue::Error(CellError::Cycle));
            }
            // The same document always evaluates to the same values.
            assert_eq!(evaluate(&d), ev, "round {round} step {step}");
        }
    }
    assert!(applied > 500, "{applied}");
}

// ---------------------------------------------------------------------------
// The numeric evaluator of `formulas.rs`
// ---------------------------------------------------------------------------

#[test]
fn the_numeric_evaluator_refuses_absurd_nesting_instead_of_overflowing() {
    let vars = BTreeMap::new();
    let parens = |n: usize| format!("{}1{}", "(".repeat(n), ")".repeat(n));
    assert_eq!(creative::eval_formula(&parens(100), &vars), Ok(1.0));
    assert_eq!(creative::eval_formula(&parens(100_000), &vars).unwrap_err().message, "formula is nested too deeply");
    assert!(creative::eval_formula(&"-".repeat(100_000), &vars).is_err());
    assert!(creative::eval_formula(&format!("{}2", "2^".repeat(100_000)), &vars).is_err());
    assert!(creative::eval_formula(&format!("{}1{}", "ABS(".repeat(100_000), ")".repeat(100_000)), &vars).is_err());
    // What worked before still works.
    assert_eq!(creative::eval_formula("=-(2^3^2) + ABS(MIN(1, -2)) * (1 + (2 * (3 + 4)))", &vars), Ok(-482.0));
    assert_eq!(creative::eval_formula("--2 + 2^-1", &vars), Ok(2.5));
    assert_eq!(creative::eval_formula(&format!("{}1", "1+".repeat(100_000)), &vars), Ok(100_001.0));
}

// ---------------------------------------------------------------------------
// Serialisation
// ---------------------------------------------------------------------------

fn json_round_trip<T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug>(value: &T) {
    let text = serde_json::to_string(value).unwrap();
    assert_eq!(&serde_json::from_str::<T>(&text).unwrap(), value, "{text}");
}

#[test]
fn public_data_types_round_trip_through_json() {
    let formula = "=IF(a > 1, SUM(t![b], $B$2:C3), \"x\" & -[@c]) + #REF! ^ 'my t'!A1";
    json_round_trip(&parse_formula(formula).unwrap());
    json_round_trip(&formula_references(formula));
    json_round_trip(&parse_formula("=1 +").unwrap_err());
    for value in [CellValue::Empty, CellValue::Number(1.5), CellValue::Number(-3.0), CellValue::Text("x".into()), CellValue::Bool(true)] {
        json_round_trip(&value);
    }
    for error in CellError::ALL {
        json_round_trip(&error);
        json_round_trip(&CellValue::Error(error));
    }
    for error in [
        EditError::NoSuchTable { table: 1 },
        EditError::RowOutOfRange { row: 2, rows: 1 },
        EditError::ColumnOutOfRange { col: 3, columns: 2 },
        EditError::EmptyName,
        EditError::DuplicateName { name: "hp".into() },
    ] {
        json_round_trip(&error);
    }
    json_round_trip(&SortDirection::Ascending);
    json_round_trip(&SortDirection::Descending);
    json_round_trip(&ColumnStats { count: 2, filled: 3, errors: 1, sum: 4.5, min: Some(1.5), max: Some(3.0), average: Some(2.25) });
    json_round_trip(&ColumnStats::default());
    json_round_trip(&PasteResult { rows: 1, cols: 2, cells_changed: 3, rows_added: 4, cols_clipped: 5 });
    json_round_trip(&CellId { table: 1, row: 2, col: 3 });
    json_round_trip(&CellAddr { col: 1, row: 2, abs_col: true, abs_row: false });
}

#[test]
fn engine_export_uses_the_same_cross_row_results_and_keeps_raw_cells() {
    let input = doc(vec![table("items", &["base", "total", "enabled"], &[
        vec![json!(12), json!("=base * 3"), json!(true)],
        vec![json!(" 5 "), json!("=B1+1"), json!(false)],
    ])]);
    let exported = creative::compile_codex(&input);
    let rows = &exported["tables"][0]["rows"];
    assert_eq!(rows[0]["computed"]["total"], 36.0);
    assert_eq!(rows[1]["computed"]["total"], 37.0);
    assert_eq!(rows[1]["raw"]["total"], "=B1+1");
    assert_eq!(rows[1]["computed"]["base"], 5.0);
    assert_eq!(rows[0]["computed"]["enabled"], 1.0);
    assert_eq!(rows[1]["computed"]["enabled"], 0.0);
}
