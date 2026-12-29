//! Spreadsheet engine of **Tablen Codex**: typed cell values, a formula language with an AST,
//! whole-document recalculation, table editing and CSV/TSV exchange. No GUI, no global state.
//!
//! # API tour
//!
//! The document is [`CodexDoc`]: tables with `columns: Vec<String>` and one `BTreeMap` per row. A
//! cell holds a JSON number, boolean or string; a string that starts with `=` is a formula; a
//! missing key or `null` is an empty cell. Cells are addressed by zero-based `(row, col)`.
//!
//! Typical calls from a grid editor:
//!
//! 1. Draw: `let ev = evaluate(&doc);` then `ev.value(table, row, col)` ([`CellValue`]) and
//!    [`format_value`] for the text of each cell; `ev.cycles` lists the cells of circular references.
//! 2. Open the cell editor: [`cell_text`] (or [`cell_input_text`] on a raw value). While the user
//!    types a formula: [`parse_formula`] for the error message and position,
//!    [`formula_references`] to colour the referenced cells, [`EvaluatedDoc::eval_formula`] for a
//!    live preview of the result.
//! 3. Commit: [`set_cell_input`] (it runs [`parse_input`]), then `evaluate` again.
//! 4. Structure: [`insert_row`], [`delete_row`], [`duplicate_row`], [`move_row`],
//!    [`insert_column`], [`delete_column`], [`rename_column`], [`move_column`], [`rename_table`]
//!    (they rewrite the formulas of the whole document), [`sort_rows`], [`fill_down`].
//! 5. Status bar: [`column_stats`], [`selection_stats`].
//! 6. Clipboard and files: [`copy_grid`], [`copy_values`], [`paste_grid`] (with [`shift_grid`]
//!    or [`shift_formula`] to move relative references when the block lands elsewhere);
//!    [`table_from_csv`], [`table_to_csv`], [`values_to_csv`]; the low level is
//!    [`parse_delimited`], [`detect_delimiter`] and [`write_delimited`].
//!
//! Every editing operation checks its indices and returns [`EditError`] instead of panicking; undo
//! is the caller's `History<CodexDoc>` snapshot.
//!
//! # Formula language
//!
//! Literals: numbers (`12`, `.5`, `1e3`), strings in double quotes (`"a ""quoted"" word"`),
//! `TRUE`/`FALSE`, error codes (`#REF!`). Arguments are separated by `,` or `;`.
//!
//! Operators, from the loosest to the tightest binding:
//!
//! | Level | Operators | Associativity |
//! |---|---|---|
//! | 1 | `=` `==` `<>` `!=` `<` `<=` `>` `>=` | left |
//! | 2 | `&` (text concatenation) | left |
//! | 3 | `+` `-` | left |
//! | 4 | `*` `/` | left |
//! | 5 | `^` | right |
//! | 6 | unary `-` `+` | prefix |
//!
//! Unary minus binds tighter than `^`, as in spreadsheets and in the older row evaluator
//! (`formulas::eval_formula`): **`-2^2` is `4`**, `2^-2` is `0.25`, `-(2^2)` is `-4`. `^` is
//! right-associative: `2^3^2` is `2^(3^2) = 512`.
//!
//! References:
//!
//! | Form | Meaning |
//! |---|---|
//! | `price` | column `price`, same row, same table |
//! | `[@unit price]` | the same, for any column name |
//! | `[price]` | the whole column `price` (a range) |
//! | `B2`, `$B$2` | cell: column letter (A is the first column), row number (1 is the first data row; the header is not addressable) |
//! | `A1:B5` | rectangular range, clipped to the table |
//! | `items!B2`, `items!A1:B5`, `items![price]`, `items![@price]` | the same in another table; `'my items'!B2` for names that are not plain identifiers; `[@price]` there means the same row index |
//!
//! A column named like a cell (`B2`, `lv1`, `hp2`): **the column wins**. A bare name is first
//! looked up among the columns of the formula's own table (exact, case-sensitive match) and is read
//! as a cell address only when no column has that name. To force the cell, write `$B$2` or
//! qualify it (`items!B2`); the endpoints of a range (`B2:B9`) are always cells. To force the
//! column, write `[@B2]`. `TRUE` and `FALSE` are keywords: a column with such a name needs
//! `[@true]`. Table and column names match exactly; function names ignore case. Inside brackets a
//! literal `]` is written `]]`, and a whole column whose name starts with `@` or `'` takes a
//! leading apostrophe (`['@x]`); inside a quoted table name a literal `'` is written `''`.
//!
//! Values and coercion: arithmetic turns booleans into 1/0, empty cells into 0 and numeric text
//! into its number; other text gives `#VALUE!`. `&` turns numbers into their [`format_number`]
//! text. Comparisons give booleans; text compares without regard to case; numbers are equal within
//! a relative tolerance of `1e-9` (so `0.1 + 0.2 = 0.3` holds); a boolean compared with a number
//! counts as 1/0; otherwise numbers sort before text and text before booleans. A multi-cell range
//! where a single value is expected gives `#VALUE!`. An error in an operand is the result (the
//! left operand first).
//!
//! Functions (see [`FUNCTION_NAMES`]): `SUM AVG AVERAGE MIN MAX COUNT COUNTA MEDIAN` (references
//! contribute only their numeric cells, text, booleans and empty cells are skipped and errors
//! propagate, except in `COUNT`/`COUNTA`; values written directly are coerced), `SUMIF COUNTIF
//! AVERAGEIF` (criteria such as `">=10"`, `"<>sword"`, `"sw*"`), `IF IFERROR AND OR NOT` (`IF`,
//! `IFERROR`, `AND` and `OR` evaluate only what they need), `ABS SIGN ROUND TRUNC FLOOR CEIL MOD
//! SQRT POW EXP LN LOG10 CLAMP LERP`, `CONCAT LEN UPPER LOWER`, and
//! `LOOKUP(source, key, result_column)`: `source` is a table name (`items` or `"items"`, keyed by
//! its first column) or a range (keyed by its leftmost column), `result_column` a column name in
//! quotes or a 1-based position inside the source; the first row whose key equals `key` (text
//! without regard to case) gives the result, no match gives `#N/A`.
//!
//! # Recalculation
//!
//! [`evaluate`] parses every formula once per distinct text, builds the dependency graph (ranges
//! are shared nodes, so `=dmg / SUM([dmg])` on every row stays linear), finds strongly connected
//! components and evaluates in dependency order. A cell is `#CYCLE!` when its formula refers to
//! itself directly or through other cells, whichever branch of an `IF` is taken; cells that merely
//! depend on such a cell receive the error through the normal propagation, the rest evaluate.
//!
//! A `LOOKUP` whose result column is written in the formula depends on the key column and on
//! that result column only; when the key is a literal or a plain cell and the key column holds no
//! formula, it depends on the one cell it will return, so rows may inherit from other rows of
//! their own column (`=LOOKUP(units, parent, "hp") * 2`) without being a cycle. With a computed
//! result column it depends on the whole source.
//!
//! Besides the classic codes (`#DIV/0!`, `#REF!`, `#NAME?`, `#VALUE!`, `#CYCLE!`) there are
//! `#NUM!` (a result that is not a finite number), `#N/A` (`LOOKUP` found nothing) and `#ERROR!`
//! (the formula does not parse).
//!
//! # Limits
//!
//! A formula is at most [`MAX_FORMULA_BYTES`] long, nests at most [`MAX_FORMULA_NESTING`]
//! parentheses, calls, signs or `^`, and chains at most [`MAX_FORMULA_DEPTH`] operations; beyond
//! that it is `#ERROR!`, never a stack overflow.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bridge::{CodexDoc, CodexTable};

// ---------------------------------------------------------------------------
// Values
// ---------------------------------------------------------------------------

/// Spreadsheet-style error carried by a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CellError {
    /// `#DIV/0!`: division by zero, or an average of no numbers.
    Div0,
    /// `#REF!`: reference to a table, column or cell that does not exist.
    Ref,
    /// `#NAME?`: unknown function or name.
    Name,
    /// `#VALUE!`: wrong type of value or wrong number of arguments.
    Value,
    /// `#CYCLE!`: the cell is part of a circular reference.
    Cycle,
    /// `#NUM!`: the result is not a finite number, or the argument is outside the function's domain.
    Num,
    /// `#N/A`: `LOOKUP` found no match.
    NotAvailable,
    /// `#ERROR!`: the formula does not parse.
    Syntax,
}

impl CellError {
    /// Every error, in declaration order.
    pub const ALL: [CellError; 8] = [
        CellError::Div0,
        CellError::Ref,
        CellError::Name,
        CellError::Value,
        CellError::Cycle,
        CellError::Num,
        CellError::NotAvailable,
        CellError::Syntax,
    ];

    /// Text shown in the cell, such as `#DIV/0!`.
    pub fn code(self) -> &'static str {
        match self {
            CellError::Div0 => "#DIV/0!",
            CellError::Ref => "#REF!",
            CellError::Name => "#NAME?",
            CellError::Value => "#VALUE!",
            CellError::Cycle => "#CYCLE!",
            CellError::Num => "#NUM!",
            CellError::NotAvailable => "#N/A",
            CellError::Syntax => "#ERROR!",
        }
    }

    /// Error whose code is `text`, ignoring case.
    pub fn from_code(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.code().eq_ignore_ascii_case(text))
    }
}

impl fmt::Display for CellError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// Evaluated content of one cell.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CellValue {
    /// Nothing in the cell.
    Empty,
    /// Finite number; never NaN, infinite or negative zero.
    Number(f64),
    /// Text.
    Text(String),
    /// `TRUE` or `FALSE`.
    Bool(bool),
    /// Error code.
    Error(CellError),
}

impl CellValue {
    /// Number value, with non-finite input turned into `#NUM!` and `-0` into `0`.
    pub fn number(n: f64) -> Self {
        if !n.is_finite() {
            CellValue::Error(CellError::Num)
        } else if n == 0.0 {
            CellValue::Number(0.0)
        } else {
            CellValue::Number(n)
        }
    }

    /// The number of a `Number` cell.
    pub fn as_number(&self) -> Option<f64> {
        match self {
            CellValue::Number(n) => Some(*n),
            _ => None,
        }
    }

    /// The error of an `Error` cell.
    pub fn as_error(&self) -> Option<CellError> {
        match self {
            CellValue::Error(e) => Some(*e),
            _ => None,
        }
    }

    /// True for an `Error` cell.
    pub fn is_error(&self) -> bool {
        matches!(self, CellValue::Error(_))
    }

    /// True for an `Empty` cell.
    pub fn is_empty(&self) -> bool {
        matches!(self, CellValue::Empty)
    }
}

static EMPTY_VALUE: CellValue = CellValue::Empty;

/// Formats a number for display: at most 15 significant digits, no trailing zeros, no `-0`.
///
/// `0.1 + 0.2` gives `0.3`. Magnitudes from `1e15` up and below `1e-9` use `1.5E+20` notation.
pub fn format_number(n: f64) -> String {
    if !n.is_finite() {
        return CellError::Num.code().to_owned();
    }
    if n == 0.0 {
        return "0".to_owned();
    }
    let sci = format!("{:.14e}", n.abs());
    let (mantissa, exp) = sci.split_once('e').unwrap_or((sci.as_str(), "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let all: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let digits = match all.trim_end_matches('0') {
        "" => "0",
        d => d,
    };
    let mut out = String::new();
    if n < 0.0 {
        out.push('-');
    }
    if !(-9..15).contains(&exp) {
        out.push_str(&digits[..1]);
        if digits.len() > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('E');
        out.push(if exp < 0 { '-' } else { '+' });
        out.push_str(&exp.unsigned_abs().to_string());
    } else if exp >= 0 {
        let int_len = exp as usize + 1;
        if digits.len() <= int_len {
            out.push_str(digits);
            out.extend(std::iter::repeat_n('0', int_len - digits.len()));
        } else {
            out.push_str(&digits[..int_len]);
            out.push('.');
            out.push_str(&digits[int_len..]);
        }
    } else {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', (-exp - 1) as usize));
        out.push_str(digits);
    }
    out
}

/// Formats a number with a fixed count of decimals (at most 15), never as `-0.00`.
pub fn format_fixed(n: f64, decimals: usize) -> String {
    if !n.is_finite() {
        return CellError::Num.code().to_owned();
    }
    let text = format!("{:.*}", decimals.min(15), n);
    match text.strip_prefix('-') {
        Some(rest) if rest.chars().all(|c| c == '0' || c == '.') => rest.to_owned(),
        _ => text,
    }
}

/// Text shown in the grid for a value: `""` for empty, `TRUE`/`FALSE`, the error code, [`format_number`].
pub fn format_value(value: &CellValue) -> String {
    match value {
        CellValue::Empty => String::new(),
        CellValue::Number(n) => format_number(*n),
        CellValue::Text(s) => s.clone(),
        CellValue::Bool(true) => "TRUE".to_owned(),
        CellValue::Bool(false) => "FALSE".to_owned(),
        CellValue::Error(e) => e.code().to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Formula AST
// ---------------------------------------------------------------------------

/// Longest formula text, in bytes, that is parsed.
pub const MAX_FORMULA_BYTES: usize = 8192;
/// Deepest nesting of parentheses, function calls, signs and `^` in one formula.
pub const MAX_FORMULA_NESTING: usize = 64;
/// Deepest expression tree of one formula; a chain of binary operators counts one level each.
pub const MAX_FORMULA_DEPTH: usize = 200;

/// Zero-based cell address with the `$` markers of its A1 notation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CellAddr {
    /// Zero-based column: `A` is 0.
    pub col: usize,
    /// Zero-based row: row number 1 is 0.
    pub row: usize,
    /// `$` before the column letters: the column stays when the formula is filled or shifted.
    pub abs_col: bool,
    /// `$` before the row number: the row stays when the formula is filled or shifted.
    pub abs_row: bool,
}

impl CellAddr {
    /// Relative address of a zero-based column and row.
    pub fn new(col: usize, row: usize) -> Self {
        Self { col, row, abs_col: false, abs_row: false }
    }

    /// A1 notation, such as `B2` or `$B$2`.
    pub fn to_a1(self) -> String {
        format!("{}{}{}{}", if self.abs_col { "$" } else { "" }, column_letters(self.col), if self.abs_row { "$" } else { "" }, self.row + 1)
    }
}

/// Column letters of a zero-based column index: 0 is `A`, 25 is `Z`, 26 is `AA`.
pub fn column_letters(col: usize) -> String {
    let mut n = col;
    let mut out = Vec::new();
    loop {
        out.push(b'A' + (n % 26) as u8);
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    out.reverse();
    String::from_utf8_lossy(&out).into_owned()
}

/// Zero-based column index of one to three column letters, ignoring case.
pub fn column_index(letters: &str) -> Option<usize> {
    if letters.is_empty() || letters.len() > 3 || !letters.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let mut n = 0usize;
    for b in letters.bytes() {
        n = n * 26 + (b.to_ascii_uppercase() - b'A') as usize + 1;
    }
    Some(n - 1)
}

/// Parses a relative A1 address without `$`, such as `B2`; `None` for anything else.
pub fn parse_a1(text: &str) -> Option<CellAddr> {
    let split = text.bytes().position(|b| !b.is_ascii_alphabetic())?;
    let (letters, digits) = text.split_at(split);
    if digits.is_empty() || digits.len() > 7 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let col = column_index(letters)?;
    let row: usize = digits.parse().ok()?;
    if row == 0 {
        return None;
    }
    Some(CellAddr::new(col, row - 1))
}

/// What a [`Reference`] points at inside its table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RefTarget {
    /// Bare name: the column of that name in the same row, or the cell when no column has that name.
    Name(String),
    /// `[@name]`: the column of that name in the same row.
    ThisRow(String),
    /// `[name]`: the whole column.
    Column(String),
    /// `$B$2`, or `B2` after a table qualifier.
    Cell(CellAddr),
    /// `A1:B5`, corners as written.
    Range(CellAddr, CellAddr),
}

/// Reference to cells of the formula's own table or of a named table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reference {
    /// Table name before `!`; `None` for the formula's own table.
    pub table: Option<String>,
    /// Cells referred to.
    pub target: RefTarget,
}

/// Prefix operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnaryOp {
    /// `-x`
    Neg,
    /// `+x`
    Plus,
}

/// Infix operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BinaryOp {
    /// `+`
    Add,
    /// `-`
    Sub,
    /// `*`
    Mul,
    /// `/`
    Div,
    /// `^`
    Pow,
    /// `&`
    Concat,
    /// `=` or `==`
    Eq,
    /// `<>` or `!=`
    Ne,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,
}

impl BinaryOp {
    /// Canonical spelling of the operator.
    pub fn symbol(self) -> &'static str {
        match self {
            BinaryOp::Add => "+",
            BinaryOp::Sub => "-",
            BinaryOp::Mul => "*",
            BinaryOp::Div => "/",
            BinaryOp::Pow => "^",
            BinaryOp::Concat => "&",
            BinaryOp::Eq => "=",
            BinaryOp::Ne => "<>",
            BinaryOp::Lt => "<",
            BinaryOp::Le => "<=",
            BinaryOp::Gt => ">",
            BinaryOp::Ge => ">=",
        }
    }

    /// Binding level, 1 (comparisons) to 5 (`^`); see the module documentation.
    pub fn level(self) -> u8 {
        match self {
            BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => 1,
            BinaryOp::Concat => 2,
            BinaryOp::Add | BinaryOp::Sub => 3,
            BinaryOp::Mul | BinaryOp::Div => 4,
            BinaryOp::Pow => 5,
        }
    }
}

/// Parsed formula.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Expr {
    /// Number literal; the parser only produces non-negative ones.
    Number(f64),
    /// String literal.
    Text(String),
    /// `TRUE` or `FALSE`.
    Bool(bool),
    /// Error literal such as `#REF!`, left behind when a referenced column or row is deleted.
    Error(CellError),
    /// Reference to one or more cells.
    Ref(Reference),
    /// Prefix operator and its operand.
    Unary(UnaryOp, Box<Expr>),
    /// Infix operator with its left and right operands.
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
    /// Function call: upper-case name and arguments.
    Call(String, Vec<Expr>),
}

impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&format_expr(self))
    }
}

/// Why a formula does not parse.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParseError {
    /// Message in English, such as ``expected `)` ``.
    pub message: String,
    /// Byte offset in the formula text where the problem was found.
    pub position: usize,
}

impl ParseError {
    fn new(message: impl Into<String>, position: usize) -> Self {
        Self { message: message.into(), position }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at position {}", self.message, self.position)
    }
}

impl std::error::Error for ParseError {}

/// A reference found in a formula text and the bytes it occupies, for highlighting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RefSpan {
    /// Byte offset of the first character of the reference.
    pub start: usize,
    /// Byte offset just past the reference.
    pub end: usize,
    /// The reference.
    pub reference: Reference,
}

// ---------------------------------------------------------------------------
// Lexer
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Ident(String),
    Cell(CellAddr),
    Bracket { name: String, this_row: bool },
    Quoted(String),
    Err(CellError),
    Plus,
    Minus,
    Star,
    Slash,
    Caret,
    Amp,
    LParen,
    RParen,
    Comma,
    Colon,
    Bang,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Debug, PartialEq)]
struct Token {
    tok: Tok,
    start: usize,
    end: usize,
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_ident_continue(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_plain_ident(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(is_ident_start) && chars.all(is_ident_continue)
}

fn is_bool_word(s: &str) -> bool {
    s.eq_ignore_ascii_case("true") || s.eq_ignore_ascii_case("false")
}

fn char_at(src: &str, i: usize) -> Option<char> {
    src.get(i..).and_then(|rest| rest.chars().next())
}

/// Lexes `$B$2`, `B$2` or `$B2` at byte `i`; the address and the offset just past it.
fn lex_dollar_cell(src: &str, i: usize) -> Option<(CellAddr, usize)> {
    let b = src.as_bytes();
    let mut j = i;
    let abs_col = b.get(j) == Some(&b'$');
    if abs_col {
        j += 1;
    }
    let letters_start = j;
    while b.get(j).is_some_and(u8::is_ascii_alphabetic) {
        j += 1;
    }
    let letters_end = j;
    let abs_row = b.get(j) == Some(&b'$');
    if abs_row {
        j += 1;
    }
    if !abs_col && !abs_row {
        return None;
    }
    let digits_start = j;
    while b.get(j).is_some_and(u8::is_ascii_digit) {
        j += 1;
    }
    if j == digits_start || j - digits_start > 7 || char_at(src, j).is_some_and(is_ident_continue) {
        return None;
    }
    let col = column_index(&src[letters_start..letters_end])?;
    let row: usize = src[digits_start..j].parse().ok()?;
    if row == 0 {
        return None;
    }
    Some((CellAddr { col, row: row - 1, abs_col, abs_row }, j))
}

/// Reads a delimited literal that starts at byte `open`; a doubled `close` stands for itself.
fn lex_delimited(src: &str, open: usize, close: char, what: &str) -> Result<(String, usize), ParseError> {
    let mut text = String::new();
    let mut i = open + 1;
    loop {
        let Some(c) = char_at(src, i) else {
            return Err(ParseError::new(format!("unterminated {what}"), open));
        };
        i += c.len_utf8();
        if c == close {
            if char_at(src, i) == Some(close) {
                text.push(close);
                i += close.len_utf8();
            } else {
                return Ok((text, i));
            }
        } else {
            text.push(c);
        }
    }
}

fn lex(src: &str) -> Result<Vec<Token>, ParseError> {
    if src.len() > MAX_FORMULA_BYTES {
        return Err(ParseError::new(format!("formula is longer than {MAX_FORMULA_BYTES} bytes"), 0));
    }
    let bytes = src.as_bytes();
    let mut i = 0;
    while let Some(c) = char_at(src, i) {
        if !c.is_whitespace() {
            break;
        }
        i += c.len_utf8();
    }
    if bytes.get(i) == Some(&b'=') {
        i += 1;
    }
    let mut out = Vec::new();
    while let Some(c) = char_at(src, i) {
        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }
        let start = i;
        if c.is_ascii_digit() || (c == '.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            if bytes.get(i) == Some(&b'.') {
                i += 1;
                while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                }
            }
            if matches!(bytes.get(i), Some(b'e' | b'E')) {
                let mut j = i + 1;
                if matches!(bytes.get(j), Some(b'+' | b'-')) {
                    j += 1;
                }
                if bytes.get(j).is_some_and(u8::is_ascii_digit) {
                    while bytes.get(j).is_some_and(u8::is_ascii_digit) {
                        j += 1;
                    }
                    i = j;
                }
            }
            let raw = &src[start..i];
            let value = raw.parse::<f64>().ok().filter(|n| n.is_finite());
            let Some(value) = value else {
                return Err(ParseError::new(format!("invalid number `{raw}`"), start));
            };
            out.push(Token { tok: Tok::Num(value), start, end: i });
            continue;
        }
        if c == '"' {
            let (text, end) = lex_delimited(src, i, '"', "string")?;
            out.push(Token { tok: Tok::Str(text), start, end });
            i = end;
            continue;
        }
        if c == '\'' {
            let (text, end) = lex_delimited(src, i, '\'', "quoted table name")?;
            out.push(Token { tok: Tok::Quoted(text), start, end });
            i = end;
            continue;
        }
        if c == '[' {
            let (text, end) = lex_delimited(src, i, ']', "`[column]` reference")?;
            // `[@name]` is the same row; a leading apostrophe is dropped, so that `['@name]`
            // can name a whole column whose name starts with `@` or with an apostrophe.
            let (name, this_row) = match text.strip_prefix('@') {
                Some(rest) => (rest.to_owned(), true),
                None => match text.strip_prefix('\'') {
                    Some(rest) => (rest.to_owned(), false),
                    None => (text, false),
                },
            };
            if name.is_empty() {
                return Err(ParseError::new("empty column name in brackets", start));
            }
            out.push(Token { tok: Tok::Bracket { name, this_row }, start, end });
            i = end;
            continue;
        }
        if c == '#' {
            let rest = &src[i..];
            let found = CellError::ALL.into_iter().find(|e| rest.get(..e.code().len()).is_some_and(|head| head.eq_ignore_ascii_case(e.code())));
            let Some(error) = found else {
                return Err(ParseError::new("unknown error code", start));
            };
            i += error.code().len();
            out.push(Token { tok: Tok::Err(error), start, end: i });
            continue;
        }
        if c == '$' || c.is_ascii_alphabetic() {
            if let Some((addr, end)) = lex_dollar_cell(src, i) {
                out.push(Token { tok: Tok::Cell(addr), start, end });
                i = end;
                continue;
            }
            if c == '$' {
                return Err(ParseError::new("`$` is only valid in a cell address such as `$B$2`", start));
            }
        }
        if is_ident_start(c) {
            while let Some(ch) = char_at(src, i) {
                if !is_ident_continue(ch) {
                    break;
                }
                i += ch.len_utf8();
            }
            out.push(Token { tok: Tok::Ident(src[start..i].to_owned()), start, end: i });
            continue;
        }
        let next = bytes.get(i + 1).copied();
        let (tok, len) = match (c, next) {
            ('<', Some(b'>')) => (Tok::Ne, 2),
            ('<', Some(b'=')) => (Tok::Le, 2),
            ('>', Some(b'=')) => (Tok::Ge, 2),
            ('!', Some(b'=')) => (Tok::Ne, 2),
            ('=', Some(b'=')) => (Tok::Eq, 2),
            ('+', _) => (Tok::Plus, 1),
            ('-', _) => (Tok::Minus, 1),
            ('*', _) => (Tok::Star, 1),
            ('/', _) => (Tok::Slash, 1),
            ('^', _) => (Tok::Caret, 1),
            ('&', _) => (Tok::Amp, 1),
            ('(', _) => (Tok::LParen, 1),
            (')', _) => (Tok::RParen, 1),
            (',', _) | (';', _) => (Tok::Comma, 1),
            (':', _) => (Tok::Colon, 1),
            ('!', _) => (Tok::Bang, 1),
            ('=', _) => (Tok::Eq, 1),
            ('<', _) => (Tok::Lt, 1),
            ('>', _) => (Tok::Gt, 1),
            _ => return Err(ParseError::new(format!("unexpected character `{c}`"), start)),
        };
        i += len;
        out.push(Token { tok, start, end: i });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------

/// A rewritable piece of a formula text: a reference, or a name inside a `LOOKUP` call.
#[derive(Clone, Debug, PartialEq)]
struct Site {
    start: usize,
    end: usize,
    kind: SiteKind,
}

#[derive(Clone, Debug, PartialEq)]
enum SiteKind {
    /// A reference; `lookup_source` marks a bare name written as the first argument of `LOOKUP`.
    Ref { reference: Reference, lookup_source: bool },
    /// String literal naming the table in the first argument of `LOOKUP`.
    LookupTable { name: String },
    /// String literal naming the result column in the third argument of `LOOKUP`.
    LookupColumn { source: Expr, name: String },
}

struct Parser<'a> {
    src: &'a str,
    toks: Vec<Token>,
    pos: usize,
    nesting: usize,
    sites: Vec<Site>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos).map(|t| &t.tok)
    }

    fn here(&self) -> usize {
        self.toks.get(self.pos).map_or(self.src.len(), |t| t.start)
    }

    fn fail<T>(&self, message: impl Into<String>) -> Result<T, ParseError> {
        Err(ParseError::new(message, self.here()))
    }

    fn unexpected<T>(&self) -> Result<T, ParseError> {
        match self.toks.get(self.pos) {
            Some(t) => self.fail(format!("unexpected `{}`", &self.src[t.start..t.end])),
            None => self.fail("unexpected end of formula"),
        }
    }

    fn enter(&mut self) -> Result<(), ParseError> {
        self.nesting += 1;
        if self.nesting > MAX_FORMULA_NESTING {
            return self.fail(format!("formula is nested deeper than {MAX_FORMULA_NESTING} levels"));
        }
        Ok(())
    }

    fn leave(&mut self) {
        self.nesting = self.nesting.saturating_sub(1);
    }

    fn deeper(&self, depth: usize) -> Result<usize, ParseError> {
        if depth >= MAX_FORMULA_DEPTH {
            return self.fail(format!("formula chains more than {MAX_FORMULA_DEPTH} operations"));
        }
        Ok(depth + 1)
    }

    fn binary_op(&self) -> Option<BinaryOp> {
        Some(match self.peek()? {
            Tok::Eq => BinaryOp::Eq,
            Tok::Ne => BinaryOp::Ne,
            Tok::Lt => BinaryOp::Lt,
            Tok::Le => BinaryOp::Le,
            Tok::Gt => BinaryOp::Gt,
            Tok::Ge => BinaryOp::Ge,
            Tok::Amp => BinaryOp::Concat,
            Tok::Plus => BinaryOp::Add,
            Tok::Minus => BinaryOp::Sub,
            Tok::Star => BinaryOp::Mul,
            Tok::Slash => BinaryOp::Div,
            _ => return None,
        })
    }

    /// Parses operators of level `min_level` and tighter; returns the tree and its depth.
    fn expr(&mut self, min_level: u8) -> Result<(Expr, usize), ParseError> {
        let (mut left, mut depth) = self.power()?;
        while let Some(op) = self.binary_op() {
            if op.level() < min_level {
                break;
            }
            self.pos += 1;
            let (right, right_depth) = self.expr(op.level() + 1)?;
            depth = self.deeper(depth.max(right_depth))?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok((left, depth))
    }

    fn power(&mut self) -> Result<(Expr, usize), ParseError> {
        let (base, base_depth) = self.unary()?;
        if !matches!(self.peek(), Some(Tok::Caret)) {
            return Ok((base, base_depth));
        }
        self.pos += 1;
        self.enter()?;
        let (exponent, exponent_depth) = self.power()?;
        self.leave();
        let depth = self.deeper(base_depth.max(exponent_depth))?;
        Ok((Expr::Binary(BinaryOp::Pow, Box::new(base), Box::new(exponent)), depth))
    }

    fn unary(&mut self) -> Result<(Expr, usize), ParseError> {
        let op = match self.peek() {
            Some(Tok::Minus) => UnaryOp::Neg,
            Some(Tok::Plus) => UnaryOp::Plus,
            _ => return self.primary(),
        };
        self.pos += 1;
        self.enter()?;
        let (operand, depth) = self.unary()?;
        self.leave();
        Ok((Expr::Unary(op, Box::new(operand)), self.deeper(depth)?))
    }

    fn push_ref(&mut self, start: usize, end: usize, reference: Reference) -> (Expr, usize) {
        self.sites.push(Site { start, end, kind: SiteKind::Ref { reference: reference.clone(), lookup_source: false } });
        (Expr::Ref(reference), 1)
    }

    /// Finishes a cell reference whose first address was just consumed: a `:` makes it a range.
    fn cell_or_range(&mut self, table: Option<String>, first: CellAddr, start: usize, end: usize) -> Result<(Expr, usize), ParseError> {
        if !matches!(self.peek(), Some(Tok::Colon)) {
            return Ok(self.push_ref(start, end, Reference { table, target: RefTarget::Cell(first) }));
        }
        self.pos += 1;
        let second = match self.toks.get(self.pos) {
            Some(Token { tok: Tok::Cell(addr), end, .. }) => Some((*addr, *end)),
            Some(Token { tok: Tok::Ident(name), end, .. }) => parse_a1(name).map(|addr| (addr, *end)),
            _ => None,
        };
        let Some((second, end)) = second else {
            return self.fail("expected a cell address after `:`");
        };
        self.pos += 1;
        Ok(self.push_ref(start, end, Reference { table, target: RefTarget::Range(first, second) }))
    }

    /// Parses what follows `table!`: a cell, a range or a bracketed column.
    fn qualified(&mut self, table: String, start: usize) -> Result<(Expr, usize), ParseError> {
        let Some(token) = self.toks.get(self.pos).cloned() else {
            return self.fail("expected a cell, a range or a `[column]` after `!`");
        };
        match token.tok {
            Tok::Cell(addr) => {
                self.pos += 1;
                self.cell_or_range(Some(table), addr, start, token.end)
            }
            Tok::Ident(name) if parse_a1(&name).is_some() => {
                self.pos += 1;
                let addr = parse_a1(&name).unwrap_or(CellAddr::new(0, 0));
                self.cell_or_range(Some(table), addr, start, token.end)
            }
            Tok::Bracket { name, this_row } => {
                self.pos += 1;
                let target = if this_row { RefTarget::ThisRow(name) } else { RefTarget::Column(name) };
                Ok(self.push_ref(start, token.end, Reference { table: Some(table), target }))
            }
            _ => self.fail("expected a cell, a range or a `[column]` after `!`"),
        }
    }

    fn call(&mut self, name: &str) -> Result<(Expr, usize), ParseError> {
        let name = name.to_uppercase();
        let is_lookup = name == "LOOKUP";
        self.enter()?;
        let mut args = Vec::new();
        let mut depth = 0;
        let mut column_literal = None;
        if matches!(self.peek(), Some(Tok::RParen)) {
            self.pos += 1;
        } else {
            loop {
                let first_tok = self.pos;
                let sites_before = self.sites.len();
                let (arg, arg_depth) = self.expr(0)?;
                depth = depth.max(arg_depth);
                if is_lookup {
                    let single = (self.pos == first_tok + 1).then(|| self.toks.get(first_tok)).flatten().map(|t| (t.start, t.end));
                    match (&arg, args.len(), single) {
                        (Expr::Ref(Reference { table: None, target: RefTarget::Name(_) }), 0, _) => {
                            if let Some(Site { kind: SiteKind::Ref { lookup_source, .. }, .. }) = self.sites.get_mut(sites_before) {
                                *lookup_source = true;
                            }
                        }
                        (Expr::Text(text), 0, Some((start, end))) => {
                            self.sites.push(Site { start, end, kind: SiteKind::LookupTable { name: text.clone() } });
                        }
                        (Expr::Text(text), 2, Some((start, end))) => column_literal = Some((start, end, text.clone())),
                        _ => {}
                    }
                }
                args.push(arg);
                match self.peek() {
                    Some(Tok::Comma) => self.pos += 1,
                    Some(Tok::RParen) => {
                        self.pos += 1;
                        break;
                    }
                    _ => return self.fail("expected `,` or `)` in function call"),
                }
            }
        }
        self.leave();
        if let Some((start, end, column)) = column_literal
            && args.len() == 3
        {
            self.sites.push(Site { start, end, kind: SiteKind::LookupColumn { source: args[0].clone(), name: column } });
        }
        Ok((Expr::Call(name, args), self.deeper(depth)?))
    }

    fn primary(&mut self) -> Result<(Expr, usize), ParseError> {
        let Some(token) = self.toks.get(self.pos).cloned() else {
            return self.fail("unexpected end of formula");
        };
        match token.tok {
            Tok::Num(n) => {
                self.pos += 1;
                Ok((Expr::Number(n), 1))
            }
            Tok::Str(s) => {
                self.pos += 1;
                Ok((Expr::Text(s), 1))
            }
            Tok::Err(e) => {
                self.pos += 1;
                Ok((Expr::Error(e), 1))
            }
            Tok::LParen => {
                self.pos += 1;
                self.enter()?;
                let inner = self.expr(0)?;
                self.leave();
                if !matches!(self.peek(), Some(Tok::RParen)) {
                    return self.fail("expected `)`");
                }
                self.pos += 1;
                Ok(inner)
            }
            Tok::Cell(addr) => {
                self.pos += 1;
                self.cell_or_range(None, addr, token.start, token.end)
            }
            Tok::Bracket { name, this_row } => {
                self.pos += 1;
                let target = if this_row { RefTarget::ThisRow(name) } else { RefTarget::Column(name) };
                Ok(self.push_ref(token.start, token.end, Reference { table: None, target }))
            }
            Tok::Quoted(name) => {
                self.pos += 1;
                if !matches!(self.peek(), Some(Tok::Bang)) {
                    return self.fail("expected `!` after a quoted table name");
                }
                self.pos += 1;
                self.qualified(name, token.start)
            }
            Tok::Ident(name) => {
                self.pos += 1;
                match self.peek() {
                    Some(Tok::LParen) => {
                        self.pos += 1;
                        self.call(&name)
                    }
                    Some(Tok::Bang) => {
                        self.pos += 1;
                        self.qualified(name, token.start)
                    }
                    Some(Tok::Colon) if parse_a1(&name).is_some() => {
                        let addr = parse_a1(&name).unwrap_or(CellAddr::new(0, 0));
                        self.cell_or_range(None, addr, token.start, token.end)
                    }
                    _ if is_bool_word(&name) => Ok((Expr::Bool(name.eq_ignore_ascii_case("true")), 1)),
                    _ => Ok(self.push_ref(token.start, token.end, Reference { table: None, target: RefTarget::Name(name) })),
                }
            }
            _ => self.unexpected(),
        }
    }
}

fn parse_with_sites(src: &str) -> Result<(Expr, Vec<Site>), ParseError> {
    let toks = lex(src)?;
    if toks.is_empty() {
        return Err(ParseError::new("empty formula", src.len()));
    }
    let mut parser = Parser { src, toks, pos: 0, nesting: 0, sites: Vec::new() };
    let (expr, _) = parser.expr(0)?;
    if parser.pos < parser.toks.len() {
        return parser.unexpected();
    }
    let mut sites = parser.sites;
    sites.sort_by_key(|s| s.start);
    Ok((expr, sites))
}

/// Parses a formula, with or without its leading `=`, into an [`Expr`].
pub fn parse_formula(text: &str) -> Result<Expr, ParseError> {
    parse_with_sites(text).map(|(expr, _)| expr)
}

/// References of a formula text with their byte spans, in text order; empty when it does not parse.
pub fn formula_references(text: &str) -> Vec<RefSpan> {
    let Ok((_, sites)) = parse_with_sites(text) else {
        return Vec::new();
    };
    sites
        .into_iter()
        .filter_map(|site| match site.kind {
            SiteKind::Ref { reference, .. } => Some(RefSpan { start: site.start, end: site.end, reference }),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Printer
// ---------------------------------------------------------------------------

fn quote_text(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

fn bracket_text(name: &str, this_row: bool) -> String {
    let lead = if this_row {
        "@"
    } else if name.starts_with(['@', '\'']) {
        "'"
    } else {
        ""
    };
    format!("[{lead}{}]", name.replace(']', "]]"))
}

fn table_prefix(name: &str) -> String {
    if is_plain_ident(name) { format!("{name}!") } else { format!("'{}'!", name.replace('\'', "''")) }
}

/// Text of a same-row reference to `name`: the bare name when that is unambiguous, else `[@name]`.
fn same_row_text(name: &str) -> String {
    if is_plain_ident(name) && !is_bool_word(name) && parse_a1(name).is_none() { name.to_owned() } else { bracket_text(name, true) }
}

/// Canonical text of a reference, such as `items![price]` or `$B$2`.
pub fn format_reference(reference: &Reference) -> String {
    let mut out = reference.table.as_deref().map(table_prefix).unwrap_or_default();
    match &reference.target {
        RefTarget::Name(name) if is_plain_ident(name) && !is_bool_word(name) => out.push_str(name),
        RefTarget::Name(name) | RefTarget::ThisRow(name) => out.push_str(&bracket_text(name, true)),
        RefTarget::Column(name) => out.push_str(&bracket_text(name, false)),
        RefTarget::Cell(addr) => out.push_str(&addr.to_a1()),
        RefTarget::Range(a, b) => {
            out.push_str(&a.to_a1());
            out.push(':');
            out.push_str(&b.to_a1());
        }
    }
    out
}

fn number_literal(n: f64) -> String {
    if !n.is_finite() {
        CellError::Num.code().to_owned()
    } else if n == 0.0 {
        "0".to_owned()
    } else if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{n}")
    } else {
        format!("{n:?}")
    }
}

fn expr_level(expr: &Expr) -> u8 {
    match expr {
        Expr::Binary(op, _, _) => op.level(),
        Expr::Unary(_, _) => 6,
        Expr::Number(n) if *n < 0.0 => 6,
        _ => 7,
    }
}

fn write_expr(expr: &Expr, min_level: u8, out: &mut String) {
    let wrap = expr_level(expr) < min_level;
    if wrap {
        out.push('(');
    }
    match expr {
        Expr::Number(n) => out.push_str(&number_literal(*n)),
        Expr::Text(s) => out.push_str(&quote_text(s)),
        Expr::Bool(b) => out.push_str(if *b { "TRUE" } else { "FALSE" }),
        Expr::Error(e) => out.push_str(e.code()),
        Expr::Ref(r) => out.push_str(&format_reference(r)),
        Expr::Unary(op, operand) => {
            out.push(if *op == UnaryOp::Neg { '-' } else { '+' });
            write_expr(operand, 6, out);
        }
        Expr::Binary(BinaryOp::Pow, base, exponent) => {
            write_expr(base, 6, out);
            out.push('^');
            write_expr(exponent, 5, out);
        }
        Expr::Binary(op, left, right) => {
            write_expr(left, op.level(), out);
            out.push(' ');
            out.push_str(op.symbol());
            out.push(' ');
            write_expr(right, op.level() + 1, out);
        }
        Expr::Call(name, args) => {
            out.push_str(name);
            out.push('(');
            for (i, arg) in args.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_expr(arg, 0, out);
            }
            out.push(')');
        }
    }
    if wrap {
        out.push(')');
    }
}

/// Canonical text of an expression, without the leading `=`; parsing it gives the same tree.
pub fn format_expr(expr: &Expr) -> String {
    let mut out = String::new();
    write_expr(expr, 0, &mut out);
    out
}

// ---------------------------------------------------------------------------
// Evaluated document
// ---------------------------------------------------------------------------

/// Position of a cell in a document: table index, zero-based row and column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CellId {
    /// Index into `CodexDoc::tables`.
    pub table: usize,
    /// Zero-based row.
    pub row: usize,
    /// Zero-based column.
    pub col: usize,
}

/// Evaluated values of one table.
#[derive(Clone, Debug, PartialEq)]
pub struct EvaluatedTable {
    /// Table name.
    pub name: String,
    /// Column names, in order.
    pub columns: Vec<String>,
    /// Number of rows.
    pub row_count: usize,
    values: Vec<CellValue>,
}

impl EvaluatedTable {
    /// Number of columns.
    pub fn col_count(&self) -> usize {
        self.columns.len()
    }

    /// Value of a cell; `Empty` outside the table.
    pub fn value(&self, row: usize, col: usize) -> &CellValue {
        if row >= self.row_count || col >= self.columns.len() {
            return &EMPTY_VALUE;
        }
        self.values.get(row * self.columns.len() + col).unwrap_or(&EMPTY_VALUE)
    }

    /// Display text of a cell, see [`format_value`].
    pub fn text(&self, row: usize, col: usize) -> String {
        format_value(self.value(row, col))
    }

    /// Values of one row, left to right; empty outside the table.
    pub fn row(&self, row: usize) -> &[CellValue] {
        let cols = self.columns.len();
        if row >= self.row_count {
            return &[];
        }
        self.values.get(row * cols..(row + 1) * cols).unwrap_or(&[])
    }

    /// Index of the first column with that name.
    pub fn column_index(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c == name)
    }
}

/// Result of [`evaluate`]: the value of every cell of every table.
#[derive(Clone, Debug, PartialEq)]
pub struct EvaluatedDoc {
    /// One entry per table of the document, in the same order.
    pub tables: Vec<EvaluatedTable>,
    /// Cells that are part of a circular reference, sorted; each of them evaluates to `#CYCLE!`.
    pub cycles: Vec<CellId>,
}

impl EvaluatedDoc {
    /// Value of a cell; `Empty` outside the document.
    pub fn value(&self, table: usize, row: usize, col: usize) -> &CellValue {
        self.tables.get(table).map_or(&EMPTY_VALUE, |t| t.value(row, col))
    }

    /// Evaluated table with that name.
    pub fn table(&self, name: &str) -> Option<&EvaluatedTable> {
        self.tables.iter().find(|t| t.name == name)
    }

    /// Evaluates a formula as if it were typed in row `row` of table `table`, against the
    /// evaluated values: a live preview. It does not detect a reference to the edited cell itself.
    pub fn eval_formula(&self, table: usize, row: usize, formula: &str) -> CellValue {
        let Ok(expr) = parse_formula(formula) else {
            return CellValue::Error(CellError::Syntax);
        };
        if table >= self.tables.len() {
            return CellValue::Error(CellError::Ref);
        }
        let meta = Meta::new(&self.tables);
        let cache = RefCell::new(Cache::default());
        Eval { tables: &self.tables, meta: &meta, cache: &cache, table, row }.eval_top(&expr)
    }
}

fn is_formula_text(text: &str) -> bool {
    text.trim_start().starts_with('=')
}

/// True when a stored cell is a formula: a string whose first non-blank character is `=`.
pub fn is_formula(value: &Value) -> bool {
    matches!(value, Value::String(s) if is_formula_text(s))
}

/// Value of a stored cell that is not a formula; a formula gives `Empty`, arrays and objects their JSON text.
pub fn literal_value(value: Option<&Value>) -> CellValue {
    match value {
        None | Some(Value::Null) => CellValue::Empty,
        Some(Value::Bool(b)) => CellValue::Bool(*b),
        Some(Value::Number(n)) => n.as_f64().map_or(CellValue::Error(CellError::Num), CellValue::number),
        Some(Value::String(s)) if is_formula_text(s) => CellValue::Empty,
        Some(Value::String(s)) => CellValue::Text(s.clone()),
        Some(other) => CellValue::Text(other.to_string()),
    }
}

// ---------------------------------------------------------------------------
// Coercion and operators
// ---------------------------------------------------------------------------

type EvalResult = Result<CellValue, CellError>;

/// Number written as plain decimal text (digits, sign, `.`, exponent), surrounding blanks ignored.
fn parse_number_text(text: &str) -> Option<f64> {
    let text = text.trim();
    if !text.bytes().any(|b| b.is_ascii_digit()) || !text.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E')) {
        return None;
    }
    text.parse::<f64>().ok().filter(|n| n.is_finite())
}

fn to_number(value: &CellValue) -> Result<f64, CellError> {
    match value {
        CellValue::Empty => Ok(0.0),
        CellValue::Number(n) => Ok(*n),
        CellValue::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        CellValue::Text(s) => parse_number_text(s).ok_or(CellError::Value),
        CellValue::Error(e) => Err(*e),
    }
}

fn to_text(value: &CellValue) -> Result<String, CellError> {
    match value {
        CellValue::Error(e) => Err(*e),
        other => Ok(format_value(other)),
    }
}

fn to_bool(value: &CellValue) -> Result<bool, CellError> {
    match value {
        CellValue::Empty => Ok(false),
        CellValue::Number(n) => Ok(*n != 0.0),
        CellValue::Bool(b) => Ok(*b),
        CellValue::Text(s) if is_bool_word(s.trim()) => Ok(s.trim().eq_ignore_ascii_case("true")),
        CellValue::Text(_) => Err(CellError::Value),
        CellValue::Error(e) => Err(*e),
    }
}

fn numbers_equal(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

fn compare_numbers(a: f64, b: f64) -> std::cmp::Ordering {
    if numbers_equal(a, b) {
        std::cmp::Ordering::Equal
    } else if a < b {
        std::cmp::Ordering::Less
    } else {
        std::cmp::Ordering::Greater
    }
}

fn cmp_ignore_case(a: &str, b: &str) -> std::cmp::Ordering {
    a.chars().flat_map(char::to_lowercase).cmp(b.chars().flat_map(char::to_lowercase))
}

fn bool_number(b: bool) -> f64 {
    if b { 1.0 } else { 0.0 }
}

/// Ordering of two values that are not errors, as the comparison operators see them.
fn compare_values(left: &CellValue, right: &CellValue) -> std::cmp::Ordering {
    use CellValue::{Bool, Empty, Number, Text};
    use std::cmp::Ordering::{Equal, Greater, Less};
    match (left, right) {
        (Empty, Empty) => Equal,
        (Empty, Number(b)) => compare_numbers(0.0, *b),
        (Number(a), Empty) => compare_numbers(*a, 0.0),
        (Empty, Text(b)) => if b.is_empty() { Equal } else { Less },
        (Text(a), Empty) => if a.is_empty() { Equal } else { Greater },
        (Empty, Bool(b)) => false.cmp(b),
        (Bool(a), Empty) => a.cmp(&false),
        (Number(a), Number(b)) => compare_numbers(*a, *b),
        (Number(a), Bool(b)) => compare_numbers(*a, bool_number(*b)),
        (Bool(a), Number(b)) => compare_numbers(bool_number(*a), *b),
        (Text(a), Text(b)) => cmp_ignore_case(a, b),
        (Bool(a), Bool(b)) => a.cmp(b),
        (Number(_), Text(_)) | (Text(_), Bool(_)) => Less,
        (Text(_), Number(_)) | (Bool(_), Text(_)) => Greater,
        _ => Equal,
    }
}

fn arithmetic(op: BinaryOp, left: &CellValue, right: &CellValue) -> EvalResult {
    let a = to_number(left)?;
    let b = to_number(right)?;
    let n = match op {
        BinaryOp::Add => a + b,
        BinaryOp::Sub => a - b,
        BinaryOp::Mul => a * b,
        BinaryOp::Div => {
            if b == 0.0 {
                return Err(CellError::Div0);
            }
            a / b
        }
        _ => {
            if a == 0.0 && b < 0.0 {
                return Err(CellError::Div0);
            }
            a.powf(b)
        }
    };
    Ok(CellValue::number(n))
}

fn binary_values(op: BinaryOp, left: &CellValue, right: &CellValue) -> CellValue {
    use std::cmp::Ordering::{Equal, Greater, Less};
    if let CellValue::Error(e) = left {
        return CellValue::Error(*e);
    }
    if let CellValue::Error(e) = right {
        return CellValue::Error(*e);
    }
    let result = match op {
        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Pow => arithmetic(op, left, right),
        BinaryOp::Concat => to_text(left).and_then(|l| to_text(right).map(|r| CellValue::Text(l + &r))),
        _ => {
            let ordering = compare_values(left, right);
            Ok(CellValue::Bool(match op {
                BinaryOp::Eq => ordering == Equal,
                BinaryOp::Ne => ordering != Equal,
                BinaryOp::Lt => ordering == Less,
                BinaryOp::Le => ordering != Greater,
                BinaryOp::Gt => ordering == Greater,
                _ => ordering != Less,
            }))
        }
    };
    result.unwrap_or_else(CellValue::Error)
}

// ---------------------------------------------------------------------------
// Criteria of SUMIF, COUNTIF and AVERAGEIF
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CritOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Debug, PartialEq)]
enum PatTok {
    Any,
    One,
    Lit(char),
}

#[derive(Clone, Debug, PartialEq)]
enum CritOperand {
    Blank,
    Number(f64),
    Bool(bool),
    Text(String),
    Pattern(Vec<PatTok>),
}

#[derive(Clone, Debug, PartialEq)]
struct Criterion {
    op: CritOp,
    operand: CritOperand,
}

fn compile_pattern(text: &str) -> Vec<PatTok> {
    let mut out = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '*' => PatTok::Any,
            '?' => PatTok::One,
            '~' => PatTok::Lit(chars.next().unwrap_or('~')),
            other => PatTok::Lit(other),
        });
    }
    out
}

fn chars_eq_ignore_case(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

fn pattern_matches(pattern: &[PatTok], text: &str) -> bool {
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some(PatTok::Any) => {
                star = Some((p, t));
                p += 1;
            }
            Some(PatTok::One) => {
                p += 1;
                t += 1;
            }
            Some(PatTok::Lit(c)) if chars_eq_ignore_case(*c, text[t]) => {
                p += 1;
                t += 1;
            }
            _ => match star {
                Some((star_p, star_t)) => {
                    p = star_p + 1;
                    t = star_t + 1;
                    star = Some((star_p, star_t + 1));
                }
                None => return false,
            },
        }
    }
    pattern.iter().skip(p).all(|tok| *tok == PatTok::Any)
}

impl Criterion {
    fn new(value: &CellValue) -> Self {
        let text = match value {
            CellValue::Number(n) => return Self { op: CritOp::Eq, operand: CritOperand::Number(*n) },
            CellValue::Bool(b) => return Self { op: CritOp::Eq, operand: CritOperand::Bool(*b) },
            CellValue::Empty | CellValue::Error(_) => return Self { op: CritOp::Eq, operand: CritOperand::Blank },
            CellValue::Text(text) => text.as_str(),
        };
        let prefixes = [(">=", CritOp::Ge), ("<=", CritOp::Le), ("<>", CritOp::Ne), (">", CritOp::Gt), ("<", CritOp::Lt), ("=", CritOp::Eq)];
        let (op, rest) = prefixes.iter().find_map(|(prefix, op)| text.strip_prefix(prefix).map(|rest| (*op, rest))).unwrap_or((CritOp::Eq, text));
        let operand = if rest.is_empty() {
            CritOperand::Blank
        } else if let Some(n) = parse_number_text(rest) {
            CritOperand::Number(n)
        } else if is_bool_word(rest.trim()) {
            CritOperand::Bool(rest.trim().eq_ignore_ascii_case("true"))
        } else if matches!(op, CritOp::Eq | CritOp::Ne) && rest.contains(['*', '?', '~']) {
            CritOperand::Pattern(compile_pattern(rest))
        } else {
            CritOperand::Text(rest.to_owned())
        };
        Self { op, operand }
    }

    fn matches(&self, cell: &CellValue) -> bool {
        use std::cmp::Ordering::{Equal, Greater, Less};
        if cell.is_error() {
            return false;
        }
        let ordering = match (&self.operand, cell) {
            (CritOperand::Blank, value) => {
                let blank = match value {
                    CellValue::Empty => true,
                    CellValue::Text(s) => s.is_empty(),
                    _ => false,
                };
                return match self.op {
                    CritOp::Eq => blank,
                    CritOp::Ne => !blank,
                    _ => false,
                };
            }
            (CritOperand::Number(x), CellValue::Number(n)) => Some(compare_numbers(*n, *x)),
            (CritOperand::Bool(x), CellValue::Bool(b)) => Some(b.cmp(x)),
            (CritOperand::Text(x), CellValue::Text(s)) => Some(cmp_ignore_case(s, x)),
            (CritOperand::Pattern(pattern), CellValue::Text(s)) => {
                let hit = pattern_matches(pattern, s);
                return if self.op == CritOp::Eq { hit } else { !hit };
            }
            _ => None,
        };
        match ordering {
            None => self.op == CritOp::Ne,
            Some(o) => match self.op {
                CritOp::Eq => o == Equal,
                CritOp::Ne => o != Equal,
                CritOp::Lt => o == Less,
                CritOp::Le => o != Greater,
                CritOp::Gt => o == Greater,
                CritOp::Ge => o != Less,
            },
        }
    }
}

// ---------------------------------------------------------------------------
// Evaluator
// ---------------------------------------------------------------------------

/// Names of the built-in functions, sorted; `AVG` is the same as `AVERAGE`.
pub const FUNCTION_NAMES: [&str; 35] = [
    "ABS", "AND", "AVERAGE", "AVERAGEIF", "AVG", "CEIL", "CLAMP", "CONCAT", "COUNT", "COUNTA", "COUNTIF", "EXP", "FLOOR", "IF", "IFERROR",
    "LEN", "LERP", "LN", "LOG10", "LOOKUP", "LOWER", "MAX", "MEDIAN", "MIN", "MOD", "NOT", "OR", "POW", "ROUND", "SIGN", "SQRT", "SUM",
    "SUMIF", "TRUNC", "UPPER",
];

/// Name lookups of the tables of a document; the first of two equal names wins.
struct Meta {
    table_index: HashMap<String, usize>,
    col_index: Vec<HashMap<String, usize>>,
}

impl Meta {
    fn new(tables: &[EvaluatedTable]) -> Self {
        let mut table_index = HashMap::new();
        let mut col_index = Vec::with_capacity(tables.len());
        for (t, table) in tables.iter().enumerate() {
            table_index.entry(table.name.clone()).or_insert(t);
            let mut cols = HashMap::new();
            for (c, name) in table.columns.iter().enumerate() {
                cols.entry(name.clone()).or_insert(c);
            }
            col_index.push(cols);
        }
        Self { table_index, col_index }
    }
}

/// Rectangle of cells of one table; rows and columns are half-open intervals.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Rect {
    table: usize,
    row0: usize,
    row1: usize,
    col0: usize,
    col1: usize,
}

impl Rect {
    fn cell(table: usize, row: usize, col: usize) -> Self {
        Self { table, row0: row, row1: row + 1, col0: col, col1: col + 1 }
    }

    fn width(&self) -> usize {
        self.col1.saturating_sub(self.col0)
    }

    fn area(&self) -> usize {
        self.width() * self.row1.saturating_sub(self.row0)
    }
}

enum Target {
    Cell(usize, usize, usize),
    Rect(Rect),
}

/// Argument of an aggregate: a value, or the cells of a reference.
enum Arg {
    Scalar(CellValue),
    Rect(Rect),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Agg {
    Sum,
    Average,
    Min,
    Max,
    Count,
    CountA,
    Median,
    SumIf,
    CountIf,
    AverageIf,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum KeyPart {
    Rect(Rect),
    Num(u64),
    Text(String),
    Bool(bool),
    Empty,
    Err(CellError),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum LookupKey {
    Num(u64),
    Text(String),
    Bool(bool),
}

fn lookup_key(value: &CellValue) -> Option<LookupKey> {
    match value {
        CellValue::Number(n) => Some(LookupKey::Num(n.to_bits())),
        CellValue::Text(s) => Some(LookupKey::Text(s.to_lowercase())),
        CellValue::Bool(b) => Some(LookupKey::Bool(*b)),
        CellValue::Empty | CellValue::Error(_) => None,
    }
}

/// Results shared by the cells of one recalculation: aggregates over ranges and `LOOKUP` indexes.
#[derive(Default)]
struct Cache {
    memo: HashMap<(Agg, Vec<(bool, KeyPart)>), EvalResult>,
    lookup: HashMap<(usize, usize, usize, usize), HashMap<LookupKey, usize>>,
    /// Whether a key column (table, column, first row, end row) holds no formula.
    constant_keys: HashMap<(usize, usize, usize, usize), bool>,
}

/// Rows and columns a `LOOKUP` searches; the key column is `col0`.
struct LookupSource {
    table: usize,
    row0: usize,
    row1: usize,
    col0: usize,
    col1: usize,
}

enum Dep {
    Cell(usize, usize, usize),
    Rect(Rect),
}

fn arity(args: &[Expr], min: usize, max: usize) -> Result<(), CellError> {
    if args.len() < min || args.len() > max { Err(CellError::Value) } else { Ok(()) }
}

/// Evaluation of formulas of one cell: `table` and `row` give the meaning of same-row references.
struct Eval<'a> {
    tables: &'a [EvaluatedTable],
    meta: &'a Meta,
    cache: &'a RefCell<Cache>,
    table: usize,
    row: usize,
}

impl<'a> Eval<'a> {
    fn cell(&self, table: usize, row: usize, col: usize) -> &'a CellValue {
        self.tables.get(table).map_or(&EMPTY_VALUE, |t| t.value(row, col))
    }

    fn rect_values(&self, rect: Rect) -> impl Iterator<Item = &'a CellValue> + use<'a> {
        let tables = self.tables;
        (rect.row0..rect.row1).flat_map(move |row| (rect.col0..rect.col1).map(move |col| tables.get(rect.table).map_or(&EMPTY_VALUE, |t| t.value(row, col))))
    }

    fn resolve(&self, reference: &Reference) -> Result<Target, CellError> {
        let t = match &reference.table {
            None => self.table,
            Some(name) => *self.meta.table_index.get(name).ok_or(CellError::Ref)?,
        };
        let table = self.tables.get(t).ok_or(CellError::Ref)?;
        let columns = self.meta.col_index.get(t).ok_or(CellError::Ref)?;
        let rows = table.row_count;
        let cols = table.columns.len();
        let same_row = |col: usize| if self.row < rows { Ok(Target::Cell(t, self.row, col)) } else { Err(CellError::Ref) };
        let cell = |addr: &CellAddr| if addr.row < rows && addr.col < cols { Ok(Target::Cell(t, addr.row, addr.col)) } else { Err(CellError::Ref) };
        match &reference.target {
            RefTarget::Name(name) => {
                if reference.table.is_none()
                    && let Some(&col) = columns.get(name)
                {
                    return same_row(col);
                }
                match parse_a1(name) {
                    Some(addr) => cell(&addr),
                    None => Err(CellError::Name),
                }
            }
            RefTarget::ThisRow(name) => same_row(*columns.get(name).ok_or(CellError::Ref)?),
            RefTarget::Column(name) => {
                let col = *columns.get(name).ok_or(CellError::Ref)?;
                Ok(Target::Rect(Rect { table: t, row0: 0, row1: rows, col0: col, col1: col + 1 }))
            }
            RefTarget::Cell(addr) => cell(addr),
            RefTarget::Range(a, b) => {
                let (row0, row1) = (a.row.min(b.row), a.row.max(b.row));
                let (col0, col1) = (a.col.min(b.col), a.col.max(b.col));
                if row0 >= rows || col0 >= cols {
                    return Err(CellError::Ref);
                }
                Ok(Target::Rect(Rect { table: t, row0, row1: (row1 + 1).min(rows), col0, col1: (col1 + 1).min(cols) }))
            }
        }
    }

    fn eval_top(&self, expr: &Expr) -> CellValue {
        match self.eval(expr) {
            CellValue::Number(n) => CellValue::number(n),
            other => other,
        }
    }

    fn eval(&self, expr: &Expr) -> CellValue {
        match expr {
            Expr::Number(n) => CellValue::number(*n),
            Expr::Text(s) => CellValue::Text(s.clone()),
            Expr::Bool(b) => CellValue::Bool(*b),
            Expr::Error(e) => CellValue::Error(*e),
            Expr::Ref(reference) => match self.resolve(reference) {
                Ok(Target::Cell(t, row, col)) => self.cell(t, row, col).clone(),
                Ok(Target::Rect(rect)) if rect.area() == 1 => self.cell(rect.table, rect.row0, rect.col0).clone(),
                Ok(Target::Rect(_)) => CellValue::Error(CellError::Value),
                Err(e) => CellValue::Error(e),
            },
            Expr::Unary(op, operand) => match to_number(&self.eval(operand)) {
                Ok(n) => CellValue::number(if *op == UnaryOp::Neg { -n } else { n }),
                Err(e) => CellValue::Error(e),
            },
            Expr::Binary(op, left, right) => {
                let left = self.eval(left);
                let right = self.eval(right);
                binary_values(*op, &left, &right)
            }
            Expr::Call(name, args) => self.call(name, args).unwrap_or_else(CellValue::Error),
        }
    }

    fn num(&self, expr: &Expr) -> Result<f64, CellError> {
        to_number(&self.eval(expr))
    }

    fn arg(&self, expr: &Expr) -> Arg {
        let Expr::Ref(reference) = expr else {
            return Arg::Scalar(self.eval(expr));
        };
        match self.resolve(reference) {
            Ok(Target::Cell(t, row, col)) => Arg::Rect(Rect::cell(t, row, col)),
            Ok(Target::Rect(rect)) => Arg::Rect(rect),
            Err(e) => Arg::Scalar(CellValue::Error(e)),
        }
    }

    fn call(&self, name: &str, args: &[Expr]) -> EvalResult {
        match name {
            "SUM" => self.aggregate(Agg::Sum, args),
            "AVG" | "AVERAGE" => self.aggregate(Agg::Average, args),
            "MIN" => self.aggregate(Agg::Min, args),
            "MAX" => self.aggregate(Agg::Max, args),
            "COUNT" => self.aggregate(Agg::Count, args),
            "COUNTA" => self.aggregate(Agg::CountA, args),
            "MEDIAN" => self.aggregate(Agg::Median, args),
            "SUMIF" => self.aggregate(Agg::SumIf, args),
            "COUNTIF" => self.aggregate(Agg::CountIf, args),
            "AVERAGEIF" => self.aggregate(Agg::AverageIf, args),
            "IF" => self.fn_if(args),
            "IFERROR" => self.fn_iferror(args),
            "AND" => self.fn_logic(args, true),
            "OR" => self.fn_logic(args, false),
            "NOT" => {
                arity(args, 1, 1)?;
                Ok(CellValue::Bool(!to_bool(&self.eval(&args[0]))?))
            }
            "ABS" | "SIGN" | "FLOOR" | "CEIL" | "SQRT" | "EXP" | "LN" | "LOG10" => self.fn_math1(name, args),
            "ROUND" => self.fn_round(true, args),
            "TRUNC" => self.fn_round(false, args),
            "MOD" | "POW" => self.fn_math2(name, args),
            "CLAMP" | "LERP" => self.fn_math3(name, args),
            "CONCAT" => self.fn_concat(args),
            "LEN" | "UPPER" | "LOWER" => self.fn_text1(name, args),
            "LOOKUP" => self.fn_lookup(args),
            _ => Err(CellError::Name),
        }
    }

    /// Evaluates an aggregate; a result over a multi-cell range is shared with the other cells.
    fn aggregate(&self, agg: Agg, args: &[Expr]) -> EvalResult {
        let args: Vec<Arg> = args.iter().map(|a| self.arg(a)).collect();
        if !args.iter().any(|a| matches!(a, Arg::Rect(r) if r.area() > 1)) {
            return self.aggregate_args(agg, &args);
        }
        // A single referenced cell is keyed by its value (a criterion taken from the row's own
        // cell must not make one entry per row); the flag keeps it apart from a written value.
        let value_part = |value: &CellValue| match value {
            CellValue::Number(n) => KeyPart::Num(n.to_bits()),
            CellValue::Text(s) => KeyPart::Text(s.clone()),
            CellValue::Bool(b) => KeyPart::Bool(*b),
            CellValue::Empty => KeyPart::Empty,
            CellValue::Error(e) => KeyPart::Err(*e),
        };
        let parts = args
            .iter()
            .map(|arg| match arg {
                Arg::Rect(rect) if rect.area() == 1 => (true, value_part(self.cell(rect.table, rect.row0, rect.col0))),
                Arg::Rect(rect) => (true, KeyPart::Rect(*rect)),
                Arg::Scalar(value) => (false, value_part(value)),
            })
            .collect();
        let key = (agg, parts);
        if let Some(found) = self.cache.borrow().memo.get(&key) {
            return found.clone();
        }
        let result = self.aggregate_args(agg, &args);
        self.cache.borrow_mut().memo.insert(key, result.clone());
        result
    }

    /// Feeds the numbers of the arguments to `each`: references give their numeric cells only.
    fn numbers(&self, args: &[Arg], mut each: impl FnMut(f64)) -> Result<(), CellError> {
        for arg in args {
            match arg {
                Arg::Scalar(CellValue::Empty) => {}
                Arg::Scalar(value) => each(to_number(value)?),
                Arg::Rect(rect) => {
                    for value in self.rect_values(*rect) {
                        match value {
                            CellValue::Number(n) => each(*n),
                            CellValue::Error(e) => return Err(*e),
                            _ => {}
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn aggregate_args(&self, agg: Agg, args: &[Arg]) -> EvalResult {
        if args.is_empty() && agg != Agg::Sum {
            return Err(CellError::Value);
        }
        match agg {
            Agg::Sum => {
                let mut sum = 0.0;
                self.numbers(args, |n| sum += n)?;
                Ok(CellValue::number(sum))
            }
            Agg::Average => {
                let (mut sum, mut count) = (0.0, 0usize);
                self.numbers(args, |n| {
                    sum += n;
                    count += 1;
                })?;
                if count == 0 { Err(CellError::Div0) } else { Ok(CellValue::number(sum / count as f64)) }
            }
            Agg::Min | Agg::Max => {
                let mut best: Option<f64> = None;
                self.numbers(args, |n| {
                    best = Some(match best {
                        None => n,
                        Some(b) if agg == Agg::Min => b.min(n),
                        Some(b) => b.max(n),
                    });
                })?;
                Ok(CellValue::number(best.unwrap_or(0.0)))
            }
            Agg::Median => {
                let mut all = Vec::new();
                self.numbers(args, |n| all.push(n))?;
                if all.is_empty() {
                    return Err(CellError::Num);
                }
                all.sort_by(f64::total_cmp);
                let mid = all.len() / 2;
                Ok(CellValue::number(if all.len() % 2 == 1 { all[mid] } else { (all[mid - 1] + all[mid]) / 2.0 }))
            }
            Agg::Count => {
                let mut count = 0usize;
                for arg in args {
                    match arg {
                        Arg::Scalar(CellValue::Empty) => {}
                        Arg::Scalar(value) => count += usize::from(to_number(value).is_ok()),
                        Arg::Rect(rect) => count += self.rect_values(*rect).filter(|v| matches!(v, CellValue::Number(_))).count(),
                    }
                }
                Ok(CellValue::Number(count as f64))
            }
            Agg::CountA => {
                let mut count = 0usize;
                for arg in args {
                    match arg {
                        Arg::Scalar(value) => count += usize::from(!value.is_empty()),
                        Arg::Rect(rect) => count += self.rect_values(*rect).filter(|v| !v.is_empty()).count(),
                    }
                }
                Ok(CellValue::Number(count as f64))
            }
            Agg::SumIf | Agg::CountIf | Agg::AverageIf => self.criteria(agg, args),
        }
    }

    fn criteria(&self, agg: Agg, args: &[Arg]) -> EvalResult {
        if args.len() < 2 || args.len() > if agg == Agg::CountIf { 2 } else { 3 } {
            return Err(CellError::Value);
        }
        let range = match &args[0] {
            Arg::Rect(rect) => *rect,
            Arg::Scalar(CellValue::Error(e)) => return Err(*e),
            Arg::Scalar(_) => return Err(CellError::Value),
        };
        let criterion = match &args[1] {
            Arg::Scalar(value) => value.clone(),
            Arg::Rect(rect) if rect.area() == 1 => self.cell(rect.table, rect.row0, rect.col0).clone(),
            Arg::Rect(_) => return Err(CellError::Value),
        };
        if let CellValue::Error(e) = criterion {
            return Err(e);
        }
        let values = match args.get(2) {
            None => range,
            Some(Arg::Rect(rect)) if rect.area() == range.area() => *rect,
            Some(Arg::Scalar(CellValue::Error(e))) => return Err(*e),
            Some(_) => return Err(CellError::Value),
        };
        let criterion = Criterion::new(&criterion);
        let (mut sum, mut count) = (0.0, 0usize);
        for (test, value) in self.rect_values(range).zip(self.rect_values(values)) {
            if !criterion.matches(test) {
                continue;
            }
            if agg == Agg::CountIf {
                count += 1;
                continue;
            }
            match value {
                CellValue::Number(n) => {
                    sum += n;
                    count += 1;
                }
                CellValue::Error(e) => return Err(*e),
                _ => {}
            }
        }
        match agg {
            Agg::CountIf => Ok(CellValue::Number(count as f64)),
            Agg::SumIf => Ok(CellValue::number(sum)),
            _ if count == 0 => Err(CellError::Div0),
            _ => Ok(CellValue::number(sum / count as f64)),
        }
    }

    fn fn_if(&self, args: &[Expr]) -> EvalResult {
        arity(args, 2, 3)?;
        if to_bool(&self.eval(&args[0]))? {
            Ok(self.eval(&args[1]))
        } else {
            Ok(args.get(2).map_or(CellValue::Bool(false), |e| self.eval(e)))
        }
    }

    fn fn_iferror(&self, args: &[Expr]) -> EvalResult {
        arity(args, 2, 2)?;
        match self.eval(&args[0]) {
            CellValue::Error(_) => Ok(self.eval(&args[1])),
            value => Ok(value),
        }
    }

    /// `AND` (`is_and`) or `OR`: stops at the first value that decides the result.
    fn fn_logic(&self, args: &[Expr], is_and: bool) -> EvalResult {
        arity(args, 1, usize::MAX)?;
        let mut seen = false;
        for expr in args {
            match self.arg(expr) {
                Arg::Scalar(value) => {
                    seen = true;
                    if to_bool(&value)? != is_and {
                        return Ok(CellValue::Bool(!is_and));
                    }
                }
                Arg::Rect(rect) => {
                    for value in self.rect_values(rect) {
                        let truth = match value {
                            CellValue::Bool(b) => *b,
                            CellValue::Number(n) => *n != 0.0,
                            CellValue::Error(e) => return Err(*e),
                            _ => continue,
                        };
                        seen = true;
                        if truth != is_and {
                            return Ok(CellValue::Bool(!is_and));
                        }
                    }
                }
            }
        }
        if seen { Ok(CellValue::Bool(is_and)) } else { Err(CellError::Value) }
    }

    fn fn_math1(&self, name: &str, args: &[Expr]) -> EvalResult {
        arity(args, 1, 1)?;
        let x = self.num(&args[0])?;
        let n = match name {
            "ABS" => x.abs(),
            "SIGN" => {
                if x > 0.0 {
                    1.0
                } else if x < 0.0 {
                    -1.0
                } else {
                    0.0
                }
            }
            "FLOOR" => x.floor(),
            "CEIL" => x.ceil(),
            "EXP" => x.exp(),
            "SQRT" if x < 0.0 => return Err(CellError::Num),
            "SQRT" => x.sqrt(),
            _ if x <= 0.0 => return Err(CellError::Num),
            "LN" => x.ln(),
            _ => x.log10(),
        };
        Ok(CellValue::number(n))
    }

    /// `ROUND` (half away from zero) or `TRUNC` to a number of decimals; negative digits round to tens.
    fn fn_round(&self, round: bool, args: &[Expr]) -> EvalResult {
        arity(args, 1, 2)?;
        let x = self.num(&args[0])?;
        let digits = match args.get(1) {
            Some(expr) => self.num(expr)?.trunc(),
            None => 0.0,
        };
        if digits > 300.0 {
            return Ok(CellValue::number(x));
        }
        if digits < -300.0 {
            return Ok(CellValue::Number(0.0));
        }
        let factor = 10f64.powi(digits.abs() as i32);
        let scaled = if digits >= 0.0 { x * factor } else { x / factor };
        if !scaled.is_finite() {
            return Ok(CellValue::number(x));
        }
        let magnitude = scaled.abs();
        // The nudge makes 1.005 * 100 = 100.49999999999999 round like the 100.5 the user wrote.
        let nudge = magnitude.max(1.0) * 1e-12;
        let whole = (if round { magnitude + 0.5 + nudge } else { magnitude + nudge }).floor().copysign(scaled);
        Ok(CellValue::number(if digits >= 0.0 { whole / factor } else { whole * factor }))
    }

    fn fn_math2(&self, name: &str, args: &[Expr]) -> EvalResult {
        arity(args, 2, 2)?;
        let a = self.eval(&args[0]);
        let b = self.eval(&args[1]);
        if name == "POW" {
            return Ok(binary_values(BinaryOp::Pow, &a, &b));
        }
        let (a, b) = (to_number(&a)?, to_number(&b)?);
        if b == 0.0 {
            return Err(CellError::Div0);
        }
        Ok(CellValue::number(a - b * (a / b).floor()))
    }

    fn fn_math3(&self, name: &str, args: &[Expr]) -> EvalResult {
        arity(args, 3, 3)?;
        let (a, b, c) = (self.num(&args[0])?, self.num(&args[1])?, self.num(&args[2])?);
        Ok(CellValue::number(if name == "CLAMP" { a.max(b.min(c)).min(b.max(c)) } else { a + (b - a) * c }))
    }

    fn fn_concat(&self, args: &[Expr]) -> EvalResult {
        let mut out = String::new();
        for expr in args {
            match self.arg(expr) {
                Arg::Scalar(value) => out.push_str(&to_text(&value)?),
                Arg::Rect(rect) => {
                    for value in self.rect_values(rect) {
                        out.push_str(&to_text(value)?);
                    }
                }
            }
        }
        Ok(CellValue::Text(out))
    }

    fn fn_text1(&self, name: &str, args: &[Expr]) -> EvalResult {
        arity(args, 1, 1)?;
        let text = to_text(&self.eval(&args[0]))?;
        Ok(match name {
            "LEN" => CellValue::Number(text.chars().count() as f64),
            "UPPER" => CellValue::Text(text.to_uppercase()),
            _ => CellValue::Text(text.to_lowercase()),
        })
    }

    /// Table or range searched by a `LOOKUP`, from its first argument.
    fn lookup_source(&self, expr: &Expr) -> Result<LookupSource, CellError> {
        let whole = |t: usize| match self.tables.get(t) {
            Some(table) if !table.columns.is_empty() => Ok(LookupSource { table: t, row0: 0, row1: table.row_count, col0: 0, col1: table.columns.len() }),
            _ => Err(CellError::Ref),
        };
        match expr {
            Expr::Text(name) => whole(*self.meta.table_index.get(name).ok_or(CellError::Ref)?),
            Expr::Ref(reference) => {
                if reference.table.is_none()
                    && let RefTarget::Name(name) = &reference.target
                    && let Some(&t) = self.meta.table_index.get(name)
                {
                    return whole(t);
                }
                match self.resolve(reference)? {
                    Target::Cell(t, row, col) => Ok(LookupSource { table: t, row0: row, row1: row + 1, col0: col, col1: col + 1 }),
                    Target::Rect(r) => Ok(LookupSource { table: r.table, row0: r.row0, row1: r.row1, col0: r.col0, col1: r.col1 }),
                }
            }
            _ => Err(CellError::Value),
        }
    }

    /// Column a `LOOKUP` returns, from the value of its third argument.
    fn lookup_column(&self, source: &LookupSource, value: &CellValue) -> Result<usize, CellError> {
        match value {
            CellValue::Error(e) => Err(*e),
            CellValue::Text(name) => self.meta.col_index.get(source.table).and_then(|cols| cols.get(name)).copied().ok_or(CellError::Ref),
            CellValue::Number(n) if n.fract() != 0.0 || *n < 1.0 => Err(CellError::Value),
            CellValue::Number(n) if *n > (source.col1 - source.col0) as f64 => Err(CellError::Ref),
            CellValue::Number(n) => Ok(source.col0 + *n as usize - 1),
            _ => Err(CellError::Value),
        }
    }

    fn fn_lookup(&self, args: &[Expr]) -> EvalResult {
        arity(args, 3, 3)?;
        let source = self.lookup_source(&args[0])?;
        let key = self.eval(&args[1]);
        if let CellValue::Error(e) = key {
            return Err(e);
        }
        let col = self.lookup_column(&source, &self.eval(&args[2]))?;
        let key = lookup_key(&key).ok_or(CellError::NotAvailable)?;
        let row = self.lookup_row(&source, &key).ok_or(CellError::NotAvailable)?;
        Ok(self.cell(source.table, row, col).clone())
    }

    /// First row of the source whose key cell equals `key`; the index of a key column is built once.
    fn lookup_row(&self, source: &LookupSource, key: &LookupKey) -> Option<usize> {
        let mut cache = self.cache.borrow_mut();
        let index = cache.lookup.entry((source.table, source.col0, source.row0, source.row1)).or_insert_with(|| {
            let mut index = HashMap::new();
            for row in source.row0..source.row1 {
                if let Some(key) = lookup_key(self.cell(source.table, row, source.col0)) {
                    index.entry(key).or_insert(row);
                }
            }
            index
        });
        index.get(key).copied()
    }

    /// Row a `LOOKUP` will match, when that is known before any formula is evaluated: the key is
    /// a literal or a plain cell and the key column holds no formula. `None` when it is not known,
    /// `Some(None)` when it is known that nothing matches.
    fn static_lookup_row(&self, source: &LookupSource, key: &Expr, is_formula: &dyn Fn(usize, usize, usize) -> bool) -> Option<Option<usize>> {
        let key = match key {
            Expr::Number(n) => CellValue::number(*n),
            Expr::Text(s) => CellValue::Text(s.clone()),
            Expr::Bool(b) => CellValue::Bool(*b),
            Expr::Ref(reference) => match self.resolve(reference).ok()? {
                Target::Cell(t, row, col) if !is_formula(t, row, col) => self.cell(t, row, col).clone(),
                _ => return None,
            },
            _ => return None,
        };
        let slot = (source.table, source.col0, source.row0, source.row1);
        let constant = *self.cache.borrow_mut().constant_keys.entry(slot).or_insert_with(|| (source.row0..source.row1).all(|row| !is_formula(source.table, row, source.col0)));
        if !constant {
            return None;
        }
        Some(lookup_key(&key).and_then(|key| self.lookup_row(source, &key)))
    }

    /// Cells and ranges the formula may read, whatever its branches decide. `is_formula` tells
    /// which cells hold formulas (their values are not known yet).
    fn collect_deps(&self, expr: &Expr, is_formula: &dyn Fn(usize, usize, usize) -> bool, out: &mut Vec<Dep>) {
        let mut stack = vec![expr];
        while let Some(expr) = stack.pop() {
            match expr {
                Expr::Ref(reference) => match self.resolve(reference) {
                    Ok(Target::Cell(t, row, col)) => out.push(Dep::Cell(t, row, col)),
                    Ok(Target::Rect(rect)) => out.push(Dep::Rect(rect)),
                    Err(_) => {}
                },
                Expr::Unary(_, operand) => stack.push(operand),
                Expr::Binary(_, left, right) => {
                    stack.push(left);
                    stack.push(right);
                }
                Expr::Call(name, args) if name == "LOOKUP" && args.len() == 3 => {
                    if let Ok(source) = self.lookup_source(&args[0]) {
                        let columns = |col0: usize, col1: usize| Dep::Rect(Rect { table: source.table, row0: source.row0, row1: source.row1, col0, col1 });
                        out.push(columns(source.col0, source.col0 + 1));
                        let literal = match &args[2] {
                            Expr::Text(s) => Some(CellValue::Text(s.clone())),
                            Expr::Number(n) => Some(CellValue::number(*n)),
                            _ => None,
                        };
                        match literal.map(|value| self.lookup_column(&source, &value)) {
                            // The result column is known: the matched cell alone when the match
                            // is known too, else the whole column.
                            Some(Ok(col)) => match self.static_lookup_row(&source, &args[1], is_formula) {
                                Some(Some(row)) => out.push(Dep::Cell(source.table, row, col)),
                                Some(None) => {}
                                None => out.push(columns(col, col + 1)),
                            },
                            Some(Err(_)) => {}
                            None => out.push(columns(0, self.tables.get(source.table).map_or(0, |t| t.columns.len()))),
                        }
                    }
                    stack.push(&args[1]);
                    stack.push(&args[2]);
                }
                Expr::Call(_, args) => stack.extend(args.iter()),
                _ => {}
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Recalculation
// ---------------------------------------------------------------------------

struct FormulaCell {
    table: usize,
    row: usize,
    col: usize,
    ast: usize,
}

const NO_FORMULA: usize = usize::MAX;
const UNVISITED: usize = usize::MAX;

/// Recalculates the document: the value of every cell, formulas in dependency order.
///
/// Cells of a circular reference get `#CYCLE!` and are listed in [`EvaluatedDoc::cycles`]; a
/// formula that does not parse gets `#ERROR!`. The work is linear in the number of cells plus the
/// sizes of the distinct ranges the formulas use.
pub fn evaluate(doc: &CodexDoc) -> EvaluatedDoc {
    // Literal values, and one syntax tree per distinct formula text.
    let mut tables: Vec<EvaluatedTable> = Vec::with_capacity(doc.tables.len());
    let mut offsets = Vec::with_capacity(doc.tables.len());
    let mut total = 0usize;
    let mut asts: Vec<Option<Expr>> = Vec::new();
    let mut ast_ids: HashMap<&str, usize> = HashMap::new();
    let mut formulas: Vec<FormulaCell> = Vec::new();
    for (t, table) in doc.tables.iter().enumerate() {
        let mut values = Vec::with_capacity(table.columns.len() * table.rows.len());
        for (r, row) in table.rows.iter().enumerate() {
            for (c, name) in table.columns.iter().enumerate() {
                let raw = row.get(name);
                if let Some(Value::String(text)) = raw
                    && is_formula_text(text)
                {
                    let ast = *ast_ids.entry(text.as_str()).or_insert_with(|| {
                        asts.push(parse_formula(text).ok());
                        asts.len() - 1
                    });
                    formulas.push(FormulaCell { table: t, row: r, col: c, ast });
                    values.push(CellValue::Empty);
                } else {
                    values.push(literal_value(raw));
                }
            }
        }
        offsets.push(total);
        total += values.len();
        tables.push(EvaluatedTable { name: table.name.clone(), columns: table.columns.clone(), row_count: table.rows.len(), values });
    }
    let meta = Meta::new(&tables);
    let cache = RefCell::new(Cache::default());
    let cell_id = |t: usize, row: usize, col: usize| offsets[t] + row * tables[t].columns.len() + col;
    let mut formula_at = vec![NO_FORMULA; total];
    for (f, formula) in formulas.iter().enumerate() {
        formula_at[cell_id(formula.table, formula.row, formula.col)] = f;
    }

    // Dependency graph: nodes are the formula cells, then one node per distinct range.
    let mut rects: Vec<Rect> = Vec::new();
    let mut rect_ids: HashMap<Rect, usize> = HashMap::new();
    let mut edges: Vec<usize> = Vec::new();
    let mut edge_start: Vec<usize> = Vec::with_capacity(formulas.len() + 1);
    let mut deps = Vec::new();
    for formula in &formulas {
        edge_start.push(edges.len());
        let Some(expr) = &asts[formula.ast] else { continue };
        deps.clear();
        let is_formula = |t: usize, row: usize, col: usize| formula_at[cell_id(t, row, col)] != NO_FORMULA;
        Eval { tables: &tables, meta: &meta, cache: &cache, table: formula.table, row: formula.row }.collect_deps(expr, &is_formula, &mut deps);
        for dep in &deps {
            match dep {
                Dep::Cell(t, row, col) => {
                    let f = formula_at[cell_id(*t, *row, *col)];
                    if f != NO_FORMULA {
                        edges.push(f);
                    }
                }
                Dep::Rect(rect) if rect.area() > 0 => {
                    let id = *rect_ids.entry(*rect).or_insert_with(|| {
                        rects.push(*rect);
                        rects.len() - 1
                    });
                    edges.push(formulas.len() + id);
                }
                Dep::Rect(_) => {}
            }
        }
    }
    edge_start.push(edges.len());

    // Strongly connected components (Tarjan, iterative): they come out dependencies first.
    let node_count = formulas.len() + rects.len();
    let neighbour = |node: usize, cursor: &mut usize| -> Option<usize> {
        if node < formulas.len() {
            let next = edges[edge_start[node]..edge_start[node + 1]].get(*cursor).copied();
            *cursor += 1;
            return next;
        }
        let rect = rects[node - formulas.len()];
        let width = rect.width().max(1);
        while *cursor < rect.area() {
            let f = formula_at[cell_id(rect.table, rect.row0 + *cursor / width, rect.col0 + *cursor % width)];
            *cursor += 1;
            if f != NO_FORMULA {
                return Some(f);
            }
        }
        None
    };
    let mut index = vec![UNVISITED; node_count];
    let mut low = vec![0usize; node_count];
    let mut on_stack = vec![false; node_count];
    let mut self_loop = vec![false; node_count];
    let mut cyclic = vec![false; node_count];
    let mut stack: Vec<usize> = Vec::new();
    let mut frames: Vec<(usize, usize)> = Vec::new();
    let mut order: Vec<usize> = Vec::with_capacity(formulas.len());
    let mut counter = 0usize;
    for root in 0..formulas.len() {
        if index[root] != UNVISITED {
            continue;
        }
        index[root] = counter;
        low[root] = counter;
        counter += 1;
        stack.push(root);
        on_stack[root] = true;
        frames.push((root, 0));
        while let Some(&(node, cursor)) = frames.last() {
            let mut cursor = cursor;
            let next = neighbour(node, &mut cursor);
            if let Some(frame) = frames.last_mut() {
                frame.1 = cursor;
            }
            match next {
                Some(other) if index[other] == UNVISITED => {
                    index[other] = counter;
                    low[other] = counter;
                    counter += 1;
                    stack.push(other);
                    on_stack[other] = true;
                    frames.push((other, 0));
                }
                Some(other) => {
                    if other == node {
                        self_loop[node] = true;
                    }
                    if on_stack[other] {
                        low[node] = low[node].min(index[other]);
                    }
                }
                None => {
                    frames.pop();
                    if let Some(&(parent, _)) = frames.last() {
                        low[parent] = low[parent].min(low[node]);
                    }
                    if low[node] == index[node] {
                        let first = stack.iter().rposition(|&n| n == node).unwrap_or(0);
                        let in_cycle = stack.len() - first > 1 || self_loop[node];
                        for member in stack.drain(first..) {
                            on_stack[member] = false;
                            cyclic[member] = in_cycle;
                            if member < formulas.len() {
                                order.push(member);
                            }
                        }
                    }
                }
            }
        }
    }

    // Evaluation, dependencies first.
    let mut cycles = Vec::new();
    for &f in &order {
        let formula = &formulas[f];
        let value = if cyclic[f] {
            cycles.push(CellId { table: formula.table, row: formula.row, col: formula.col });
            CellValue::Error(CellError::Cycle)
        } else {
            match &asts[formula.ast] {
                Some(expr) => Eval { tables: &tables, meta: &meta, cache: &cache, table: formula.table, row: formula.row }.eval_top(expr),
                None => CellValue::Error(CellError::Syntax),
            }
        };
        let slot = formula.row * tables[formula.table].columns.len() + formula.col;
        tables[formula.table].values[slot] = value;
    }
    cycles.sort();
    EvaluatedDoc { tables, cycles }
}

// ---------------------------------------------------------------------------
// Cell input
// ---------------------------------------------------------------------------

/// Why an editing operation was refused; the document is unchanged.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EditError {
    /// The document has no table with that index.
    NoSuchTable {
        /// Index that was asked for.
        table: usize,
    },
    /// Row index outside the table (or outside what the operation accepts).
    RowOutOfRange {
        /// Index that was asked for.
        row: usize,
        /// Number of rows of the table.
        rows: usize,
    },
    /// Column index outside the table (or outside what the operation accepts).
    ColumnOutOfRange {
        /// Index that was asked for.
        col: usize,
        /// Number of columns of the table.
        columns: usize,
    },
    /// A column or table name must have at least one non-blank character.
    EmptyName,
    /// Another column of the table, or another table of the document, already has that name.
    DuplicateName {
        /// The name that is taken.
        name: String,
    },
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditError::NoSuchTable { table } => write!(f, "no table with index {table}"),
            EditError::RowOutOfRange { row, rows } => write!(f, "row {row} is outside the table ({rows} rows)"),
            EditError::ColumnOutOfRange { col, columns } => write!(f, "column {col} is outside the table ({columns} columns)"),
            EditError::EmptyName => f.write_str("the name is empty"),
            EditError::DuplicateName { name } => write!(f, "the name `{name}` is already used"),
        }
    }
}

impl std::error::Error for EditError {}

/// Number, boolean or text a plain field stands for; shared by typed input and CSV import.
fn infer_value(text: &str) -> Value {
    let trimmed = text.trim();
    if let Some(n) = parse_number_text(trimmed) {
        if let Ok(int) = trimmed.parse::<i64>() {
            return Value::Number(int.into());
        }
        // A float without a fraction is stored as the integer it is: `1.0`, `1e0` and `1` are one value.
        if n.fract() == 0.0 && n.abs() < 1e15 {
            return Value::Number((n as i64).into());
        }
        if let Some(number) = serde_json::Number::from_f64(n) {
            return Value::Number(number);
        }
    }
    if is_bool_word(trimmed) {
        return Value::Bool(trimmed.eq_ignore_ascii_case("true"));
    }
    Value::String(text.to_owned())
}

/// Turns what the user typed into the value to store.
///
/// Blank text is `null` (empty cell); text starting with `=` is a formula, kept as typed; a
/// number (`12`, `-1.5`, `1e3`) or `true`/`false` in any case becomes that JSON value (a number
/// without a fraction is stored as an integer: `1.0` and `1e3` give `1` and `1000`); anything
/// else is text, kept as typed. A leading apostrophe forces text and is dropped (`'12` is the text
/// `12`), except before `=`, where it stays because a stored string starting with `=` is a formula.
pub fn parse_input(text: &str) -> Value {
    if text.trim().is_empty() {
        return Value::Null;
    }
    if is_formula_text(text) {
        return Value::String(text.to_owned());
    }
    if let Some(rest) = text.strip_prefix('\'') {
        return Value::String(if is_formula_text(rest) { text.to_owned() } else { rest.to_owned() });
    }
    infer_value(text)
}

/// Text to show in the cell editor for a stored value: [`parse_input`] of it gives the value back.
///
/// Text that would be read as something else (`"12"`, `"true"`, `""`, a leading apostrophe) gets
/// a leading apostrophe. Arrays and objects are shown as JSON and come back as text.
pub fn cell_input_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(b) => (if *b { "TRUE" } else { "FALSE" }).to_owned(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() && f.fract() == 0.0 && f.abs() < 1e15 => format!("{f}"),
            _ => n.to_string(),
        },
        Value::String(s) if is_formula_text(s) => s.clone(),
        Value::String(s) => {
            let keeps = match s.strip_prefix('\'') {
                Some(rest) => is_formula_text(rest),
                None => parse_input(s) == *value,
            };
            if keeps { s.clone() } else { format!("'{s}") }
        }
        other => other.to_string(),
    }
}

/// Stored value of a cell; `None` for an empty cell or a position outside the table.
pub fn cell_value(table: &CodexTable, row: usize, col: usize) -> Option<&Value> {
    let name = table.columns.get(col)?;
    table.rows.get(row)?.get(name).filter(|v| !v.is_null())
}

/// Text to show in the cell editor for a cell of a table; empty outside the table.
pub fn cell_text(table: &CodexTable, row: usize, col: usize) -> String {
    cell_value(table, row, col).map(cell_input_text).unwrap_or_default()
}

/// Stores `value` under `name` in a row map (`None` and `null` remove the key); true when it changed.
fn store(row: &mut BTreeMap<String, Value>, name: &str, value: Option<Value>) -> bool {
    let value = value.filter(|v| !v.is_null());
    let old = row.get(name).filter(|v| !v.is_null());
    if old == value.as_ref() {
        return false;
    }
    match value {
        Some(v) => {
            row.insert(name.to_owned(), v);
        }
        None => {
            row.remove(name);
        }
    }
    true
}

fn check_cell(table: &CodexTable, row: usize, col: usize) -> Result<(), EditError> {
    if row >= table.rows.len() {
        return Err(EditError::RowOutOfRange { row, rows: table.rows.len() });
    }
    if col >= table.columns.len() {
        return Err(EditError::ColumnOutOfRange { col, columns: table.columns.len() });
    }
    Ok(())
}

/// Stores a value in a cell (`null` empties it); `Ok(true)` when the cell changed.
pub fn set_cell(table: &mut CodexTable, row: usize, col: usize, value: Value) -> Result<bool, EditError> {
    check_cell(table, row, col)?;
    let name = table.columns[col].clone();
    Ok(store(&mut table.rows[row], &name, Some(value)))
}

/// Stores what the user typed in a cell, through [`parse_input`]; `Ok(true)` when the cell changed.
pub fn set_cell_input(table: &mut CodexTable, row: usize, col: usize, text: &str) -> Result<bool, EditError> {
    set_cell(table, row, col, parse_input(text))
}

// ---------------------------------------------------------------------------
// Formula rewriting
// ---------------------------------------------------------------------------

/// Replaces sites of a formula text, leaving every other byte as written; `None` when nothing
/// changes or the formula does not parse.
fn rewrite_text(source: &str, mut replace: impl FnMut(&Site) -> Option<String>) -> Option<String> {
    let (_, sites) = parse_with_sites(source).ok()?;
    let mut out = String::new();
    let mut last = 0;
    for site in &sites {
        if site.start < last {
            continue;
        }
        if let Some(text) = replace(site) {
            out.push_str(&source[last..site.start]);
            out.push_str(&text);
            last = site.end;
        }
    }
    if last == 0 {
        return None;
    }
    out.push_str(&source[last..]);
    Some(out)
}

/// Rewrites the sites of every formula of the document; `replace` gets the index of the table
/// the formula is in and must not depend on the row. Returns the number of formula cells changed.
fn rewrite_formulas(doc: &mut CodexDoc, mut replace: impl FnMut(usize, &Site) -> Option<String>) -> usize {
    let mut changed = 0;
    for (t, table) in doc.tables.iter_mut().enumerate() {
        let mut memo: HashMap<String, Option<String>> = HashMap::new();
        for row in &mut table.rows {
            for value in row.values_mut() {
                let Value::String(text) = value else { continue };
                if !is_formula_text(text) {
                    continue;
                }
                let new = match memo.get(text.as_str()) {
                    Some(known) => known.clone(),
                    None => {
                        let new = rewrite_text(text, |site| replace(t, site));
                        memo.insert(text.clone(), new.clone());
                        new
                    }
                };
                if let Some(new) = new {
                    *text = new;
                    changed += 1;
                }
            }
        }
    }
    changed
}

/// Change of the row or column indices of a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AxisEdit {
    Keep,
    Insert(usize),
    Delete(usize),
    Move { from: usize, to: usize },
}

impl AxisEdit {
    /// New index of a single row or column; `None` when it was deleted.
    fn index(self, i: usize) -> Option<usize> {
        match self {
            AxisEdit::Keep => Some(i),
            AxisEdit::Insert(at) => Some(if i >= at { i + 1 } else { i }),
            AxisEdit::Delete(at) if i == at => None,
            AxisEdit::Delete(at) => Some(if i > at { i - 1 } else { i }),
            AxisEdit::Move { from, to } if i == from => Some(to),
            AxisEdit::Move { from, to } => {
                let without = if i > from { i - 1 } else { i };
                Some(if without >= to { without + 1 } else { without })
            }
        }
    }

    /// New inclusive bounds of a range: it grows and shrinks with insertions and deletions
    /// inside it; when a row or column moves, a range one row tall (one column wide) follows it
    /// and a larger one keeps its place; `None` when all of it was deleted.
    fn span(self, lo: usize, hi: usize) -> Option<(usize, usize)> {
        match self {
            AxisEdit::Move { .. } if lo == hi => self.index(lo).map(|i| (i, i)),
            AxisEdit::Keep | AxisEdit::Move { .. } => Some((lo, hi)),
            AxisEdit::Insert(at) => Some((if at <= lo { lo + 1 } else { lo }, if at <= hi { hi + 1 } else { hi })),
            AxisEdit::Delete(at) if lo == hi && lo == at => None,
            AxisEdit::Delete(at) => Some((if at < lo { lo - 1 } else { lo }, if at <= hi { hi - 1 } else { hi })),
        }
    }
}

/// Structural change of one table, as the A1 references into it see it.
struct A1Edit<'a> {
    table_name: &'a str,
    /// Column names before the change: a bare name among them is a column, not a cell.
    before: &'a [String],
    /// Column names after the change: a bare cell address among them must be qualified.
    after: &'a [String],
    rows: AxisEdit,
    cols: AxisEdit,
}

/// The A1 addresses of a reference: a cell, or the two corners of a range.
fn a1_parts(reference: &Reference, lookup_source: bool, columns: &[String]) -> Option<(CellAddr, Option<CellAddr>)> {
    match &reference.target {
        RefTarget::Cell(a) => Some((*a, None)),
        RefTarget::Range(a, b) => Some((*a, Some(*b))),
        RefTarget::Name(name) if reference.table.is_none() && !lookup_source && !columns.iter().any(|c| c == name) => Some((parse_a1(name)?, None)),
        _ => None,
    }
}

/// Text of a rewritten single-cell reference; a bare address that a column name would capture is qualified.
fn cell_ref_text(reference: &Reference, addr: CellAddr, own_table: &str, columns: &[String]) -> String {
    let text = addr.to_a1();
    match &reference.table {
        Some(name) => format!("{}{text}", table_prefix(name)),
        None if columns.contains(&text) => format!("{}{text}", table_prefix(own_table)),
        None => text,
    }
}

/// New text of an A1 reference into the edited table; `None` when it stays as written.
fn remap_a1(reference: &Reference, lookup_source: bool, edit: &A1Edit) -> Option<String> {
    let (first, second) = a1_parts(reference, lookup_source, edit.before)?;
    let Some(second) = second else {
        let (Some(col), Some(row)) = (edit.cols.index(first.col), edit.rows.index(first.row)) else {
            return Some(CellError::Ref.code().to_owned());
        };
        let moved = CellAddr { col, row, ..first };
        let new_text = moved.to_a1();
        // The text the reference would have: as written when it stays, the new address when it
        // moves. If a column now has that name the bare text would be read as the column, so the
        // reference gets the table qualifier.
        let plain = match &reference.target {
            RefTarget::Name(name) if moved == first => name.as_str(),
            _ => new_text.as_str(),
        };
        let captured = reference.table.is_none() && edit.after.iter().any(|c| c == plain);
        if moved == first && !captured {
            return None;
        }
        return Some(match &reference.table {
            Some(name) => format!("{}{new_text}", table_prefix(name)),
            None if captured => format!("{}{new_text}", table_prefix(edit.table_name)),
            None => new_text,
        });
    };
    let cols = edit.cols.span(first.col.min(second.col), first.col.max(second.col));
    let rows = edit.rows.span(first.row.min(second.row), first.row.max(second.row));
    let (Some((col0, col1)), Some((row0, row1))) = (cols, rows) else {
        return Some(CellError::Ref.code().to_owned());
    };
    let (first_col, second_col) = if first.col <= second.col { (col0, col1) } else { (col1, col0) };
    let (first_row, second_row) = if first.row <= second.row { (row0, row1) } else { (row1, row0) };
    let (a, b) = (CellAddr { col: first_col, row: first_row, ..first }, CellAddr { col: second_col, row: second_row, ..second });
    if a == first && b == second {
        return None;
    }
    Some(format!("{}{}:{}", reference.table.as_deref().map(table_prefix).unwrap_or_default(), a.to_a1(), b.to_a1()))
}

/// True when a reference written in table `site_table` points into table `table`.
fn targets_table(reference: &Reference, site_table: usize, table: usize, table_name: &str) -> bool {
    match &reference.table {
        Some(name) => name == table_name,
        None => site_table == table,
    }
}

/// Table a `LOOKUP` written in table `site_table` searches, from its first argument.
fn lookup_table(source: &Expr, site_table: usize, table_names: &[String]) -> Option<usize> {
    let by_name = |name: &str| table_names.iter().position(|t| t == name);
    match source {
        Expr::Text(name) => by_name(name),
        Expr::Ref(Reference { table: None, target: RefTarget::Name(name) }) => by_name(name).or(Some(site_table)),
        Expr::Ref(Reference { table: None, .. }) => Some(site_table),
        Expr::Ref(Reference { table: Some(name), .. }) => by_name(name),
        _ => None,
    }
}

/// Rewrites the A1 references into `table` after a structural change; returns the formula cells changed.
fn apply_a1_edit(doc: &mut CodexDoc, table: usize, rows: AxisEdit, cols: AxisEdit, after: &[String]) -> usize {
    let Some(target) = doc.tables.get(table) else { return 0 };
    let (name, before) = (target.name.clone(), target.columns.clone());
    let edit = A1Edit { table_name: &name, before: &before, after, rows, cols };
    rewrite_formulas(doc, |t, site| match &site.kind {
        SiteKind::Ref { reference, lookup_source } if targets_table(reference, t, table, &name) => remap_a1(reference, *lookup_source, &edit),
        _ => None,
    })
}

/// Moved copy of a formula: relative A1 parts shift, `$` parts stay; `None` when nothing changes.
fn shift_text(source: &str, table_name: &str, columns: &[String], d_rows: i64, d_cols: i64) -> Option<String> {
    if d_rows == 0 && d_cols == 0 {
        return None;
    }
    let moved = |a: CellAddr| -> Option<CellAddr> {
        let col = if a.abs_col { a.col as i64 } else { (a.col as i64).checked_add(d_cols)? };
        let row = if a.abs_row { a.row as i64 } else { (a.row as i64).checked_add(d_rows)? };
        (col >= 0 && row >= 0).then_some(CellAddr { col: col as usize, row: row as usize, ..a })
    };
    rewrite_text(source, |site| {
        let SiteKind::Ref { reference, lookup_source } = &site.kind else { return None };
        let (first, second) = a1_parts(reference, *lookup_source, columns)?;
        match second {
            None => match moved(first) {
                None => Some(CellError::Ref.code().to_owned()),
                Some(a) if a == first => None,
                Some(a) => Some(cell_ref_text(reference, a, table_name, columns)),
            },
            Some(second) => match (moved(first), moved(second)) {
                (Some(a), Some(b)) if a == first && b == second => None,
                (Some(a), Some(b)) => Some(format!("{}{}:{}", reference.table.as_deref().map(table_prefix).unwrap_or_default(), a.to_a1(), b.to_a1())),
                _ => Some(CellError::Ref.code().to_owned()),
            },
        }
    })
}

/// Text of a formula of `table` moved `d_rows` down and `d_cols` right, as fill and paste do.
///
/// Relative parts of A1 references shift, parts marked with `$` stay, column-name references
/// are untouched; an address pushed above row 1 or left of column A becomes `#REF!`. Text that
/// is not a parsable formula is returned unchanged.
pub fn shift_formula(table: &CodexTable, text: &str, d_rows: i64, d_cols: i64) -> String {
    shift_text(text, &table.name, &table.columns, d_rows, d_cols).unwrap_or_else(|| text.to_owned())
}

/// Shifts every formula of a row map, see [`shift_text`].
fn shift_row(row: &mut BTreeMap<String, Value>, table_name: &str, columns: &[String], d_rows: i64) {
    for value in row.values_mut() {
        if let Value::String(text) = value
            && is_formula_text(text)
            && let Some(new) = shift_text(text, table_name, columns, d_rows, 0)
        {
            *text = new;
        }
    }
}

// ---------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------

fn table_of(doc: &CodexDoc, table: usize) -> Result<&CodexTable, EditError> {
    doc.tables.get(table).ok_or(EditError::NoSuchTable { table })
}

fn check_row(doc: &CodexDoc, table: usize, row: usize, allow_end: bool) -> Result<(), EditError> {
    let rows = table_of(doc, table)?.rows.len();
    if row < rows || (allow_end && row == rows) { Ok(()) } else { Err(EditError::RowOutOfRange { row, rows }) }
}

fn check_col(doc: &CodexDoc, table: usize, col: usize, allow_end: bool) -> Result<(), EditError> {
    let columns = table_of(doc, table)?.columns.len();
    if col < columns || (allow_end && col == columns) { Ok(()) } else { Err(EditError::ColumnOutOfRange { col, columns }) }
}

/// Inserts an empty row before row `at` (`at` may be the row count, to append).
///
/// A1 references of the whole document that point at or below the new row move down and ranges
/// that span it grow. Returns the number of formula cells rewritten.
pub fn insert_row(doc: &mut CodexDoc, table: usize, at: usize) -> Result<usize, EditError> {
    check_row(doc, table, at, true)?;
    let columns = doc.tables[table].columns.clone();
    let rewritten = apply_a1_edit(doc, table, AxisEdit::Insert(at), AxisEdit::Keep, &columns);
    doc.tables[table].rows.insert(at, BTreeMap::new());
    Ok(rewritten)
}

/// Deletes a row.
///
/// A1 references to its cells become `#REF!`, references below it move up and ranges that span
/// it shrink. Returns the number of formula cells rewritten.
pub fn delete_row(doc: &mut CodexDoc, table: usize, row: usize) -> Result<usize, EditError> {
    check_row(doc, table, row, false)?;
    let columns = doc.tables[table].columns.clone();
    // The row goes first, so that its own formulas are neither rewritten nor counted.
    doc.tables[table].rows.remove(row);
    Ok(apply_a1_edit(doc, table, AxisEdit::Delete(row), AxisEdit::Keep, &columns))
}

/// Inserts a copy of a row right below it; the copy's formulas are shifted one row, as a paste would.
///
/// The rest of the document sees an insertion at `row + 1`. Returns the number of formula cells
/// rewritten outside the new row.
pub fn duplicate_row(doc: &mut CodexDoc, table: usize, row: usize) -> Result<usize, EditError> {
    check_row(doc, table, row, false)?;
    let source = &doc.tables[table];
    let columns = source.columns.clone();
    let mut copy = source.rows[row].clone();
    shift_row(&mut copy, &source.name, &columns, 1);
    let rewritten = apply_a1_edit(doc, table, AxisEdit::Insert(row + 1), AxisEdit::Keep, &columns);
    doc.tables[table].rows.insert(row + 1, copy);
    Ok(rewritten)
}

/// Moves a row so that it ends at index `to`.
///
/// A1 references to single cells, and ranges one row tall, follow the rows they pointed at;
/// taller ranges keep their rectangle. Returns the number of formula cells rewritten.
pub fn move_row(doc: &mut CodexDoc, table: usize, from: usize, to: usize) -> Result<usize, EditError> {
    check_row(doc, table, from, false)?;
    check_row(doc, table, to, false)?;
    if from == to {
        return Ok(0);
    }
    let columns = doc.tables[table].columns.clone();
    let rewritten = apply_a1_edit(doc, table, AxisEdit::Move { from, to }, AxisEdit::Keep, &columns);
    let rows = &mut doc.tables[table].rows;
    let moved = rows.remove(from);
    rows.insert(to, moved);
    Ok(rewritten)
}

// ---------------------------------------------------------------------------
// Columns and tables
// ---------------------------------------------------------------------------

fn check_new_name<'a>(name: &str, mut taken: impl Iterator<Item = &'a String>) -> Result<(), EditError> {
    if name.trim().is_empty() {
        return Err(EditError::EmptyName);
    }
    if taken.any(|other| other == name) {
        return Err(EditError::DuplicateName { name: name.to_owned() });
    }
    Ok(())
}

/// A column name not used in the table yet: `base`, else `base_2`, `base_3`, ...
pub fn unique_column_name(table: &CodexTable, base: &str) -> String {
    let base = if base.trim().is_empty() { "column" } else { base };
    let taken = |name: &str| table.columns.iter().any(|c| c == name);
    if !taken(base) {
        return base.to_owned();
    }
    (2usize..).map(|n| format!("{base}_{n}")).find(|name| !taken(name)).unwrap_or_else(|| base.to_owned())
}

/// Inserts an empty column named `name` before column `at` (`at` may be the column count).
///
/// The name must not be blank or already used. A1 references of the whole document that point
/// at or right of the new column move right, ranges that span it grow, and bare cell addresses
/// that the new name would capture are qualified with the table name. Returns the number of
/// formula cells rewritten.
pub fn insert_column(doc: &mut CodexDoc, table: usize, at: usize, name: &str) -> Result<usize, EditError> {
    check_col(doc, table, at, true)?;
    check_new_name(name, doc.tables[table].columns.iter())?;
    let mut after = doc.tables[table].columns.clone();
    after.insert(at, name.to_owned());
    let rewritten = apply_a1_edit(doc, table, AxisEdit::Keep, AxisEdit::Insert(at), &after);
    let target = &mut doc.tables[table];
    for row in &mut target.rows {
        row.remove(name);
    }
    target.columns = after;
    Ok(rewritten)
}

/// Deletes a column and its cells.
///
/// Every reference to it in the document (`name`, `[@name]`, `[name]`, with or without the
/// table qualifier, and A1 cells of that column) becomes `#REF!`; A1 references right of it move
/// left and ranges that span it shrink. Returns the number of formula cells rewritten.
pub fn delete_column(doc: &mut CodexDoc, table: usize, col: usize) -> Result<usize, EditError> {
    check_col(doc, table, col, false)?;
    let target = &doc.tables[table];
    let (table_name, before) = (target.name.clone(), target.columns.clone());
    let table_names: Vec<String> = doc.tables.iter().map(|t| t.name.clone()).collect();
    let name = before[col].clone();
    let mut after = before.clone();
    after.remove(col);
    let still_used = after.contains(&name);
    // The cells go first, so that the column's own formulas are neither rewritten nor counted.
    if !still_used {
        for row in &mut doc.tables[table].rows {
            row.remove(&name);
        }
    }
    let edit = A1Edit { table_name: &table_name, before: &before, after: &after, rows: AxisEdit::Keep, cols: AxisEdit::Delete(col) };
    let rewritten = rewrite_formulas(doc, |t, site| {
        let SiteKind::Ref { reference, lookup_source } = &site.kind else { return None };
        if !targets_table(reference, t, table, &table_name) {
            return None;
        }
        let names_column = match &reference.target {
            RefTarget::Name(n) => reference.table.is_none() && *n == name && !(*lookup_source && table_names.contains(n)),
            RefTarget::ThisRow(n) | RefTarget::Column(n) => *n == name,
            _ => false,
        };
        if names_column {
            return (!still_used).then(|| CellError::Ref.code().to_owned());
        }
        remap_a1(reference, *lookup_source, &edit)
    });
    doc.tables[table].columns = after;
    Ok(rewritten)
}

/// Renames a column and rewrites every formula of the document that refers to it.
///
/// Only reference tokens change (`hp`, `[@hp]`, `[hp]`, `units![hp]`, and the quoted result
/// column of a `LOOKUP` into this table); longer names such as `hp_max`, string literals and the
/// rest of the text are left byte for byte. A new name that is not a plain identifier, or that
/// reads as a cell address or as `TRUE`/`FALSE`, is written `[@new name]`. The name must not be
/// blank or already used. Returns the number of formula cells rewritten.
pub fn rename_column(doc: &mut CodexDoc, table: usize, col: usize, new_name: &str) -> Result<usize, EditError> {
    check_col(doc, table, col, false)?;
    let target = &doc.tables[table];
    let (table_name, before) = (target.name.clone(), target.columns.clone());
    let old = before[col].clone();
    if old == new_name {
        return Ok(0);
    }
    check_new_name(new_name, before.iter())?;
    let table_names: Vec<String> = doc.tables.iter().map(|t| t.name.clone()).collect();
    let mut after = before.clone();
    after[col] = new_name.to_owned();
    // Another column with the old name keeps the references and the cells.
    let still_used = after.contains(&old);
    let edit = A1Edit { table_name: &table_name, before: &before, after: &after, rows: AxisEdit::Keep, cols: AxisEdit::Keep };
    let rewritten = rewrite_formulas(doc, |t, site| match &site.kind {
        SiteKind::Ref { reference, lookup_source } if targets_table(reference, t, table, &table_name) => {
            let prefix = reference.table.as_deref().map(table_prefix).unwrap_or_default();
            match &reference.target {
                RefTarget::Name(n) if reference.table.is_none() && *n == old && !(*lookup_source && table_names.contains(n)) => (!still_used).then(|| same_row_text(new_name)),
                RefTarget::ThisRow(n) if *n == old => (!still_used).then(|| format!("{prefix}{}", bracket_text(new_name, true))),
                RefTarget::Column(n) if *n == old => (!still_used).then(|| format!("{prefix}{}", bracket_text(new_name, false))),
                _ => remap_a1(reference, *lookup_source, &edit),
            }
        }
        SiteKind::LookupColumn { source, name } if *name == old && !still_used && lookup_table(source, t, &table_names) == Some(table) => Some(quote_text(new_name)),
        _ => None,
    });
    let target = &mut doc.tables[table];
    for row in &mut target.rows {
        let value = if still_used { row.get(&old).cloned() } else { row.remove(&old) };
        match value {
            Some(v) => {
                row.insert(new_name.to_owned(), v);
            }
            None => {
                row.remove(new_name);
            }
        }
    }
    target.columns = after;
    Ok(rewritten)
}

/// Moves a column so that it ends at index `to`; the cells keep their values.
///
/// A1 references to single cells, and ranges one column wide, follow the columns they pointed
/// at; wider ranges keep their rectangle. Returns the number of formula cells rewritten.
pub fn move_column(doc: &mut CodexDoc, table: usize, from: usize, to: usize) -> Result<usize, EditError> {
    check_col(doc, table, from, false)?;
    check_col(doc, table, to, false)?;
    if from == to {
        return Ok(0);
    }
    let mut after = doc.tables[table].columns.clone();
    let moved = after.remove(from);
    after.insert(to, moved);
    let rewritten = apply_a1_edit(doc, table, AxisEdit::Keep, AxisEdit::Move { from, to }, &after);
    doc.tables[table].columns = after;
    Ok(rewritten)
}

/// Renames a table and rewrites every `old!…` qualifier and `LOOKUP(old, …)` source of the document.
///
/// The name must not be blank or used by another table. Returns the number of formula cells rewritten.
pub fn rename_table(doc: &mut CodexDoc, table: usize, new_name: &str) -> Result<usize, EditError> {
    let old = table_of(doc, table)?.name.clone();
    if old == new_name {
        return Ok(0);
    }
    check_new_name(new_name, doc.tables.iter().map(|t| &t.name))?;
    let bare_ok = is_plain_ident(new_name) && !is_bool_word(new_name);
    let rewritten = rewrite_formulas(doc, |_, site| match &site.kind {
        SiteKind::Ref { reference, .. } if reference.table.as_deref() == Some(old.as_str()) => {
            Some(format_reference(&Reference { table: Some(new_name.to_owned()), target: reference.target.clone() }))
        }
        SiteKind::Ref { reference: Reference { table: None, target: RefTarget::Name(n) }, lookup_source: true } if *n == old => {
            Some(if bare_ok { new_name.to_owned() } else { quote_text(new_name) })
        }
        SiteKind::LookupTable { name } if *name == old => Some(quote_text(new_name)),
        _ => None,
    });
    doc.tables[table].name = new_name.to_owned();
    Ok(rewritten)
}

// ---------------------------------------------------------------------------
// Sort, fill, statistics
// ---------------------------------------------------------------------------

/// Direction of [`sort_rows`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortDirection {
    /// Smallest number first, text from A to Z, `FALSE` before `TRUE`.
    Ascending,
    /// Largest number first, text from Z to A, `TRUE` before `FALSE`.
    Descending,
}

/// Order of the rows of an evaluated table sorted by a column: `order[i]` is the current index of
/// the row that goes to position `i`.
///
/// In both directions numbers come first, then text (compared without regard to case), then
/// booleans, then errors, then empty cells; the direction only reverses the order inside
/// numbers, text and booleans. The sort is stable: rows with equal keys keep their order.
pub fn sort_order(table: &EvaluatedTable, col: usize, direction: SortDirection) -> Vec<usize> {
    let rank = |value: &CellValue| match value {
        CellValue::Number(_) => 0,
        CellValue::Text(_) => 1,
        CellValue::Bool(_) => 2,
        CellValue::Error(_) => 3,
        CellValue::Empty => 4,
    };
    let mut order: Vec<usize> = (0..table.row_count).collect();
    order.sort_by(|&a, &b| {
        let (left, right) = (table.value(a, col), table.value(b, col));
        rank(left).cmp(&rank(right)).then_with(|| {
            let within = match (left, right) {
                (CellValue::Number(x), CellValue::Number(y)) => x.total_cmp(y),
                (CellValue::Text(x), CellValue::Text(y)) => cmp_ignore_case(x, y),
                (CellValue::Bool(x), CellValue::Bool(y)) => x.cmp(y),
                _ => std::cmp::Ordering::Equal,
            };
            if direction == SortDirection::Descending { within.reverse() } else { within }
        })
    });
    order
}

/// Sorts the rows of a table by the evaluated values of a column, see [`sort_order`].
///
/// Returns the order that was applied (`order[i]` is the former index of the row now at `i`).
/// Relative A1 references inside a moved row keep their offset (a formula that pointed at its
/// own row still does); references from other cells are not retargeted, as in spreadsheets.
pub fn sort_rows(doc: &mut CodexDoc, table: usize, col: usize, direction: SortDirection) -> Result<Vec<usize>, EditError> {
    check_col(doc, table, col, false)?;
    let evaluated = evaluate(doc);
    let order = match evaluated.tables.get(table) {
        Some(values) => sort_order(values, col, direction),
        None => return Err(EditError::NoSuchTable { table }),
    };
    let target = &mut doc.tables[table];
    let (name, columns) = (target.name.clone(), target.columns.clone());
    let mut old: Vec<Option<BTreeMap<String, Value>>> = std::mem::take(&mut target.rows).into_iter().map(Some).collect();
    target.rows = order
        .iter()
        .enumerate()
        .filter_map(|(new_index, &old_index)| {
            let mut row = old.get_mut(old_index)?.take()?;
            shift_row(&mut row, &name, &columns, new_index as i64 - old_index as i64);
            Some(row)
        })
        .collect();
    Ok(order)
}

/// Copies the cells of row `top` into the rows below it down to `bottom`, for the columns
/// `left..=right` (all bounds inclusive), shifting relative A1 references like [`shift_formula`].
///
/// Returns the number of cells that changed.
pub fn fill_down(table: &mut CodexTable, top: usize, left: usize, bottom: usize, right: usize) -> Result<usize, EditError> {
    let (rows, columns) = (table.rows.len(), table.columns.len());
    if top > bottom || bottom >= rows {
        return Err(EditError::RowOutOfRange { row: bottom.max(top), rows });
    }
    if left > right || right >= columns {
        return Err(EditError::ColumnOutOfRange { col: right.max(left), columns });
    }
    let mut changed = 0;
    for col in left..=right {
        let name = table.columns[col].clone();
        let source = table.rows[top].get(&name).filter(|v| !v.is_null()).cloned();
        for row in top + 1..=bottom {
            let value = match &source {
                Some(Value::String(text)) if is_formula_text(text) => Some(Value::String(shift_formula(table, text, (row - top) as i64, 0))),
                other => other.clone(),
            };
            changed += usize::from(store(&mut table.rows[row], &name, value));
        }
    }
    Ok(changed)
}

/// Statistics of a column or of a selection of evaluated cells, for the status bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ColumnStats {
    /// Number of numeric cells.
    pub count: usize,
    /// Number of cells that are not empty (numbers, text, booleans and errors).
    pub filled: usize,
    /// Number of error cells.
    pub errors: usize,
    /// Sum of the numeric cells; 0 when there is none.
    pub sum: f64,
    /// Smallest numeric cell.
    pub min: Option<f64>,
    /// Largest numeric cell.
    pub max: Option<f64>,
    /// Mean of the numeric cells.
    pub average: Option<f64>,
}

/// Statistics of the evaluated values of one column; text, booleans and errors are not numbers.
pub fn column_stats(table: &EvaluatedTable, col: usize) -> ColumnStats {
    selection_stats(table, 0, col, table.row_count.saturating_sub(1), col)
}

/// Statistics of the evaluated values of the cells from `(top, left)` to `(bottom, right)`,
/// inclusive and clipped to the table.
pub fn selection_stats(table: &EvaluatedTable, top: usize, left: usize, bottom: usize, right: usize) -> ColumnStats {
    let mut stats = ColumnStats::default();
    if table.row_count == 0 || table.columns.is_empty() {
        return stats;
    }
    for row in top..=bottom.min(table.row_count - 1) {
        for col in left..=right.min(table.columns.len() - 1) {
            match table.value(row, col) {
                CellValue::Empty => continue,
                CellValue::Number(n) => {
                    stats.count += 1;
                    stats.sum += n;
                    stats.min = Some(stats.min.map_or(*n, |m| m.min(*n)));
                    stats.max = Some(stats.max.map_or(*n, |m| m.max(*n)));
                }
                CellValue::Error(_) => stats.errors += 1,
                _ => {}
            }
            stats.filled += 1;
        }
    }
    if stats.count > 0 {
        stats.average = Some(stats.sum / stats.count as f64);
    }
    stats
}

// ---------------------------------------------------------------------------
// CSV, TSV and the clipboard
// ---------------------------------------------------------------------------

/// Parses delimited text (RFC 4180) into records of fields.
///
/// A field that starts with a double quote runs to the closing quote and may contain the
/// delimiter, line breaks and `""` for one quote. Records end with CRLF, LF or CR; a UTF-8 byte
/// order mark is skipped; the final line break does not start a record; an empty line is a
/// record with one empty field; records keep their own lengths (ragged rows are not padded).
/// It never fails: a quote inside an unquoted field is literal, text after a closing quote is
/// appended to the field, an unterminated quote runs to the end of the text.
pub fn parse_delimited(text: &str, delimiter: char) -> Vec<Vec<String>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut records = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut field_start = true;
    let mut pending = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c != '"' {
                field.push(c);
            } else if chars.peek() == Some(&'"') {
                chars.next();
                field.push('"');
            } else {
                quoted = false;
            }
            continue;
        }
        if c == '\r' || c == '\n' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            record.push(std::mem::take(&mut field));
            records.push(std::mem::take(&mut record));
            field_start = true;
            pending = false;
            continue;
        }
        pending = true;
        if c == '"' && field_start {
            quoted = true;
            field_start = false;
        } else if c == delimiter {
            record.push(std::mem::take(&mut field));
            field_start = true;
        } else {
            field.push(c);
            field_start = false;
        }
    }
    if pending {
        record.push(field);
        records.push(record);
    }
    records
}

/// Guesses the delimiter of delimited text among comma, semicolon and tab.
///
/// It counts each candidate outside quotes in the first 64 non-empty lines and prefers the one
/// that appears the same number of times on every line, then the one with the most per line; a
/// tie, or no delimiter at all, gives comma before semicolon before tab.
pub fn detect_delimiter(text: &str) -> char {
    const CANDIDATES: [char; 3] = [',', ';', '\t'];
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines: Vec<[usize; 3]> = Vec::new();
    let mut current = [0usize; 3];
    let mut quoted = false;
    let mut blank = true;
    for c in text.chars() {
        if c == '"' {
            quoted = !quoted;
            blank = false;
        } else if quoted {
            continue;
        } else if c == '\r' || c == '\n' {
            if !blank {
                lines.push(current);
            }
            current = [0; 3];
            blank = true;
            if lines.len() >= 64 {
                break;
            }
        } else {
            blank = false;
            if let Some(i) = CANDIDATES.iter().position(|d| *d == c) {
                current[i] += 1;
            }
        }
    }
    if !blank {
        lines.push(current);
    }
    let mut best = 0;
    let mut best_score = (false, 0usize, 0usize);
    for i in 0..CANDIDATES.len() {
        let min = lines.iter().map(|line| line[i]).min().unwrap_or(0);
        let max = lines.iter().map(|line| line[i]).max().unwrap_or(0);
        let total: usize = lines.iter().map(|line| line[i]).sum();
        let score = (min > 0 && min == max, min, total);
        if score > best_score {
            best = i;
            best_score = score;
        }
    }
    CANDIDATES[best]
}

fn write_field(out: &mut String, field: &str, quote: bool) {
    if quote {
        out.push('"');
        out.push_str(&field.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(field);
    }
}

/// Writes records as delimited text; every record ends with `line_ending`.
///
/// A field is quoted, with its quotes doubled, when it contains the delimiter, a double quote,
/// CR or LF. [`parse_delimited`] reads the text back to the same records.
pub fn write_delimited(records: &[Vec<String>], delimiter: char, line_ending: &str) -> String {
    let mut out = String::new();
    for record in records {
        for (i, field) in record.iter().enumerate() {
            if i > 0 {
                out.push(delimiter);
            }
            write_field(&mut out, field, field.contains([delimiter, '"', '\r', '\n']));
        }
        out.push_str(line_ending);
    }
    out
}

/// Builds a table from delimited text whose first record is the header; the delimiter is detected.
pub fn table_from_csv(name: &str, text: &str) -> CodexTable {
    table_from_delimited(name, text, detect_delimiter(text))
}

/// Builds a table from delimited text whose first record is the header.
///
/// Empty lines are skipped. Header names are trimmed; an empty one becomes `column_N` (N counts
/// from 1) and a repeated one gets `_2`, `_3`; a row longer than the header adds such columns.
/// Fields become numbers, booleans (`true`/`false` in any case), formulas (leading `=`) or text
/// kept as written; a blank field, or one missing from a short row, is an empty cell.
pub fn table_from_delimited(name: &str, text: &str, delimiter: char) -> CodexTable {
    let mut records = parse_delimited(text, delimiter);
    records.retain(|record| !(record.len() <= 1 && record.iter().all(|field| field.trim().is_empty())));
    let width = records.iter().map(Vec::len).max().unwrap_or(0);
    let mut records = records.into_iter();
    let header = records.next().unwrap_or_default();
    let mut columns: Vec<String> = Vec::with_capacity(width);
    for i in 0..width {
        let base = match header.get(i).map(|h| h.trim()) {
            Some(h) if !h.is_empty() => h.to_owned(),
            _ => format!("column_{}", i + 1),
        };
        let mut unique = base.clone();
        let mut n = 2;
        while columns.contains(&unique) {
            unique = format!("{base}_{n}");
            n += 1;
        }
        columns.push(unique);
    }
    let rows = records
        .map(|record| {
            let mut row = BTreeMap::new();
            for (column, field) in columns.iter().zip(record) {
                if field.trim().is_empty() {
                    continue;
                }
                let value = if is_formula_text(&field) { Value::String(field) } else { infer_value(&field) };
                row.insert(column.clone(), value);
            }
            row
        })
        .collect();
    CodexTable { name: name.to_owned(), columns, rows }
}

/// Writes a table as delimited text: the header, then the stored value of every cell (a formula
/// as its text, booleans as `true`/`false`, numbers as JSON writes them); lines end with LF.
pub fn table_to_csv(table: &CodexTable, delimiter: char) -> String {
    let mut records = Vec::with_capacity(table.rows.len() + 1);
    records.push(table.columns.clone());
    for row in &table.rows {
        records.push(
            table
                .columns
                .iter()
                .map(|column| match row.get(column) {
                    None | Some(Value::Null) => String::new(),
                    Some(Value::String(s)) => s.clone(),
                    Some(other) => other.to_string(),
                })
                .collect(),
        );
    }
    write_delimited(&records, delimiter, "\n")
}

/// Writes the evaluated values of a table as delimited text: the header, then the display text
/// ([`format_value`]) of every cell; lines end with LF.
pub fn values_to_csv(table: &EvaluatedTable, delimiter: char) -> String {
    let mut records = Vec::with_capacity(table.row_count + 1);
    records.push(table.columns.clone());
    for row in 0..table.row_count {
        records.push(table.row(row).iter().map(format_value).collect());
    }
    write_delimited(&records, delimiter, "\n")
}

/// What [`paste_grid`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasteResult {
    /// Rows of the pasted block.
    pub rows: usize,
    /// Columns of the pasted block (its widest row).
    pub cols: usize,
    /// Cells whose stored value changed.
    pub cells_changed: usize,
    /// Rows appended to the table to make room.
    pub rows_added: usize,
    /// Columns of the block that fell right of the last column and were dropped.
    pub cols_clipped: usize,
}

/// Pastes clipboard text with its top-left cell at `(row, col)`.
///
/// The text is tab-separated, as spreadsheets put it on the clipboard (quoted fields may hold
/// tabs and line breaks). Every field goes through [`parse_input`]; an empty field empties its
/// cell. Rows are appended when the block runs past the last row (`row` may be the row count);
/// columns past the last column are dropped. Formulas are pasted as written: use
/// [`shift_formula`] first when the source position is known.
pub fn paste_grid(table: &mut CodexTable, row: usize, col: usize, text: &str) -> Result<PasteResult, EditError> {
    if row > table.rows.len() {
        return Err(EditError::RowOutOfRange { row, rows: table.rows.len() });
    }
    if col >= table.columns.len() {
        return Err(EditError::ColumnOutOfRange { col, columns: table.columns.len() });
    }
    let records = parse_delimited(text, '\t');
    let cols = records.iter().map(Vec::len).max().unwrap_or(0);
    let mut result = PasteResult { rows: records.len(), cols, cols_clipped: cols.saturating_sub(table.columns.len() - col), ..PasteResult::default() };
    for (i, record) in records.iter().enumerate() {
        while table.rows.len() <= row + i {
            table.rows.push(BTreeMap::new());
            result.rows_added += 1;
        }
        for (j, field) in record.iter().enumerate() {
            let Some(name) = table.columns.get(col + j).cloned() else { break };
            result.cells_changed += usize::from(store(&mut table.rows[row + i], &name, Some(parse_input(field))));
        }
    }
    Ok(result)
}

/// Clipboard text of rows of fields: tabs between fields, LF between rows.
fn write_clipboard(rows: &[Vec<String>]) -> String {
    let mut out = String::new();
    for (i, row) in rows.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        for (j, field) in row.iter().enumerate() {
            if j > 0 {
                out.push('\t');
            }
            write_field(&mut out, field, field.starts_with('"') || field.contains(['\t', '\r', '\n']));
        }
    }
    // A last row made of one empty cell would vanish without its own line break.
    if rows.last().is_some_and(|row| row.len() == 1 && row[0].is_empty()) {
        out.push('\n');
    }
    out
}

/// Clipboard text of a block of `row_count` by `col_count` cells starting at `(row, col)`,
/// clipped to the table: the editable text of each cell ([`cell_input_text`]), so formulas stay
/// formulas and [`paste_grid`] restores the same cells.
///
/// Tabs separate cells and LF separates rows, with no line break at the end (except after a last
/// row that is a single empty cell). A field that contains a tab or a line break, or starts
/// with a double quote, is quoted with its quotes doubled.
pub fn copy_grid(table: &CodexTable, row: usize, col: usize, row_count: usize, col_count: usize) -> String {
    let row_end = row.saturating_add(row_count).min(table.rows.len());
    let col_end = col.saturating_add(col_count).min(table.columns.len());
    let rows: Vec<Vec<String>> = (row..row_end).map(|r| (col..col_end).map(|c| cell_text(table, r, c)).collect()).filter(|cells: &Vec<String>| !cells.is_empty()).collect();
    write_clipboard(&rows)
}

/// Clipboard text with every formula moved `d_rows` down and `d_cols` right ([`shift_formula`]):
/// what to hand to [`paste_grid`] when a block copied with [`copy_grid`] at one position is
/// pasted at another. Fields that are not formulas are kept; the text is written back in the
/// format of [`copy_grid`].
pub fn shift_grid(table: &CodexTable, text: &str, d_rows: i64, d_cols: i64) -> String {
    let mut rows = parse_delimited(text, '\t');
    for field in rows.iter_mut().flatten() {
        if is_formula_text(field) {
            *field = shift_formula(table, field, d_rows, d_cols);
        }
    }
    write_clipboard(&rows)
}

/// Clipboard text of a block of evaluated cells, in the format of [`copy_grid`] but with the
/// displayed values ([`format_value`]) instead of the formulas.
pub fn copy_values(table: &EvaluatedTable, row: usize, col: usize, row_count: usize, col_count: usize) -> String {
    let row_end = row.saturating_add(row_count).min(table.row_count);
    let col_end = col.saturating_add(col_count).min(table.columns.len());
    let rows: Vec<Vec<String>> = (row..row_end).map(|r| (col..col_end).map(|c| table.text(r, c)).collect()).filter(|cells: &Vec<String>| !cells.is_empty()).collect();
    write_clipboard(&rows)
}
