//! Pure-Rust formula and expression engine for `Tablen Codex`, `Plandra CAD`,
//! and `Kadrel Motion`.
//!
//! Supports optional leading `=`, floating-point literals, `+ - * / ^`, unary
//! minus, parentheses, column/variable identifiers, and built-in functions:
//! `SUM`, `AVG`, `MIN`, `MAX`, `CLAMP`, `LERP`, `ROUND`, `FLOOR`, `CEIL`,
//! `ABS`, and `IF(cond, then, else)`.
//!
//! This is the numeric evaluator over named variables. The spreadsheet engine of Tablen Codex,
//! with typed cells, cell and range references across tables, a dependency graph and editing
//! operations, is [`crate::sheet`]; it has the same operators, precedence and functions.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Parse or evaluation error returned by [`eval_formula`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormulaError {
    pub message: String,
}

impl std::fmt::Display for FormulaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for FormulaError {}

impl FormulaError {
    fn new(msg: impl Into<String>) -> Self {
        Self { message: msg.into() }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Num(f64),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Caret,
    LParen,
    RParen,
    Comma,
    Gt,
    Lt,
    Eq,
    Gte,
    Lte,
    Neq,
}

fn tokenize(input: &str) -> Result<Vec<Token>, FormulaError> {
    let mut out = Vec::new();
    let chars: Vec<char> = input.trim().trim_start_matches('=').chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit())) {
            let start = i;
            let mut seen_dot = false;
            while i < chars.len() {
                let ch = chars[i];
                if ch.is_ascii_digit() {
                    i += 1;
                } else if ch == '.' && !seen_dot {
                    seen_dot = true;
                    i += 1;
                } else {
                    break;
                }
            }
            let raw: String = chars[start..i].iter().collect();
            let val = raw.parse::<f64>().map_err(|_| FormulaError::new(format!("invalid number `{raw}`")))?;
            out.push(Token::Num(val));
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let ident: String = chars[start..i].iter().collect();
            out.push(Token::Ident(ident));
            continue;
        }
        let next = chars.get(i + 1).copied();
        let tok = match (c, next) {
            ('>', Some('=')) => { i += 1; Token::Gte }
            ('<', Some('=')) => { i += 1; Token::Lte }
            ('!', Some('=')) => { i += 1; Token::Neq }
            ('=', Some('=')) => { i += 1; Token::Eq }
            ('+', _) => Token::Plus,
            ('-', _) => Token::Minus,
            ('*', _) => Token::Star,
            ('/', _) => Token::Slash,
            ('^', _) => Token::Caret,
            ('(', _) => Token::LParen,
            (')', _) => Token::RParen,
            (',', _) => Token::Comma,
            ('>', _) => Token::Gt,
            ('<', _) => Token::Lt,
            ('=', _) => Token::Eq,
            _ => return Err(FormulaError::new(format!("unexpected character `{c}`"))),
        };
        out.push(tok);
        i += 1;
    }
    Ok(out)
}

/// Deepest nesting of parentheses, call arguments, signs and `^` chains that [`eval_formula`]
/// accepts; beyond it the formula is refused instead of overflowing the stack.
const MAX_NESTING: usize = 128;

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    vars: &'a BTreeMap<String, f64>,
    depth: usize,
}

impl<'a> Parser<'a> {
    /// Runs `parse` one nesting level deeper, see [`MAX_NESTING`].
    fn nested(&mut self, parse: fn(&mut Self) -> Result<f64, FormulaError>) -> Result<f64, FormulaError> {
        if self.depth >= MAX_NESTING {
            return Err(FormulaError::new("formula is nested too deeply"));
        }
        self.depth += 1;
        let result = parse(self);
        self.depth -= 1;
        result
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        let t = self.tokens.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn parse_cmp(&mut self) -> Result<f64, FormulaError> {
        let mut left = self.parse_add()?;
        while let Some(op) = self.peek().cloned() {
            let cmp = match op {
                Token::Gt => { self.next(); let r = self.parse_add()?; (left > r) as i32 as f64 }
                Token::Lt => { self.next(); let r = self.parse_add()?; (left < r) as i32 as f64 }
                Token::Gte => { self.next(); let r = self.parse_add()?; (left >= r) as i32 as f64 }
                Token::Lte => { self.next(); let r = self.parse_add()?; (left <= r) as i32 as f64 }
                Token::Eq => { self.next(); let r = self.parse_add()?; ((left - r).abs() < 1e-9) as i32 as f64 }
                Token::Neq => { self.next(); let r = self.parse_add()?; ((left - r).abs() >= 1e-9) as i32 as f64 }
                _ => break,
            };
            left = cmp;
        }
        Ok(left)
    }

    fn parse_add(&mut self) -> Result<f64, FormulaError> {
        let mut left = self.parse_mul()?;
        while let Some(op) = self.peek() {
            match op {
                Token::Plus => { self.next(); left += self.parse_mul()?; }
                Token::Minus => { self.next(); left -= self.parse_mul()?; }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_mul(&mut self) -> Result<f64, FormulaError> {
        let mut left = self.parse_pow()?;
        while let Some(op) = self.peek() {
            match op {
                Token::Star => { self.next(); left *= self.parse_pow()?; }
                Token::Slash => {
                    self.next();
                    let right = self.parse_pow()?;
                    if right.abs() < 1e-12 {
                        return Err(FormulaError::new("division by zero"));
                    }
                    left /= right;
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_pow(&mut self) -> Result<f64, FormulaError> {
        let base = self.parse_unary()?;
        if matches!(self.peek(), Some(Token::Caret)) {
            self.next();
            let exp = self.nested(Self::parse_pow)?;
            Ok(base.powf(exp))
        } else {
            Ok(base)
        }
    }

    fn parse_unary(&mut self) -> Result<f64, FormulaError> {
        match self.peek() {
            Some(Token::Minus) => { self.next(); Ok(-self.nested(Self::parse_unary)?) }
            Some(Token::Plus) => { self.next(); self.nested(Self::parse_unary) }
            _ => self.parse_primary(),
        }
    }

    fn parse_args(&mut self) -> Result<Vec<f64>, FormulaError> {
        let mut args = Vec::new();
        if matches!(self.peek(), Some(Token::RParen)) {
            self.next();
            return Ok(args);
        }
        loop {
            args.push(self.nested(Self::parse_cmp)?);
            match self.peek() {
                Some(Token::Comma) => { self.next(); }
                Some(Token::RParen) => { self.next(); break; }
                _ => return Err(FormulaError::new("expected `,` or `)` in function call")),
            }
        }
        Ok(args)
    }

    fn parse_primary(&mut self) -> Result<f64, FormulaError> {
        match self.next() {
            Some(Token::Num(n)) => Ok(n),
            Some(Token::LParen) => {
                let v = self.nested(Self::parse_cmp)?;
                match self.next() {
                    Some(Token::RParen) => Ok(v),
                    _ => Err(FormulaError::new("expected closing `)`")),
                }
            }
            Some(Token::Ident(name)) => {
                if matches!(self.peek(), Some(Token::LParen)) {
                    self.next();
                    let args = self.parse_args()?;
                    eval_builtin(&name, &args)
                } else {
                    self.vars
                        .get(&name)
                        .copied()
                        .ok_or_else(|| FormulaError::new(format!("unknown variable `{name}`")))
                }
            }
            Some(other) => Err(FormulaError::new(format!("unexpected token `{other:?}`"))),
            None => Err(FormulaError::new("unexpected end of expression")),
        }
    }
}

fn eval_builtin(name: &str, args: &[f64]) -> Result<f64, FormulaError> {
    let upper = name.to_ascii_uppercase();
    let need = |n: usize| -> Result<(), FormulaError> {
        if args.len() != n {
            Err(FormulaError::new(format!("{upper} expects {n} arguments, got {}", args.len())))
        } else {
            Ok(())
        }
    };
    let val = match upper.as_str() {
        "SUM" => args.iter().sum(),
        "AVG" => {
            if args.is_empty() { return Err(FormulaError::new("AVG expects at least 1 argument")); }
            args.iter().sum::<f64>() / args.len() as f64
        }
        "MIN" => args.iter().copied().reduce(f64::min).ok_or_else(|| FormulaError::new("MIN expects at least 1 argument"))?,
        "MAX" => args.iter().copied().reduce(f64::max).ok_or_else(|| FormulaError::new("MAX expects at least 1 argument"))?,
        "CLAMP" => { need(3)?; args[0].clamp(args[1].min(args[2]), args[1].max(args[2])) }
        "LERP" => { need(3)?; args[0] + (args[1] - args[0]) * args[2] }
        "ROUND" => { need(1)?; args[0].round() }
        "FLOOR" => { need(1)?; args[0].floor() }
        "CEIL" => { need(1)?; args[0].ceil() }
        "ABS" => { need(1)?; args[0].abs() }
        "IF" => { need(3)?; if args[0].abs() > 1e-12 { args[1] } else { args[2] } }
        _ => return Err(FormulaError::new(format!("unknown function `{name}`"))),
    };
    Ok(val)
}

/// Evaluate a formula string against a map of numeric variables.
pub fn eval_formula(expr: &str, vars: &BTreeMap<String, f64>) -> Result<f64, FormulaError> {
    let tokens = tokenize(expr)?;
    if tokens.is_empty() {
        return Err(FormulaError::new("empty formula"));
    }
    let mut parser = Parser { tokens: &tokens, pos: 0, vars, depth: 0 };
    let val = parser.parse_cmp()?;
    if parser.pos < tokens.len() {
        return Err(FormulaError::new("trailing tokens in formula"));
    }
    if !val.is_finite() {
        return Err(FormulaError::new("formula evaluated to non-finite number"));
    }
    Ok(val)
}

/// Evaluate all numeric and formula (`=...`) cells in a single `CodexTable` row.
///
/// Formula columns resolve against already-known numeric values and run in a
/// bounded multi-pass loop so forward references between columns converge.
pub fn evaluate_table_row(columns: &[String], row: &BTreeMap<String, Value>) -> BTreeMap<String, f64> {
    let mut resolved = BTreeMap::new();
    let mut pending = Vec::new();
    for col in columns {
        let Some(val) = row.get(col) else { continue };
        match val {
            Value::Number(n) => {
                if let Some(f) = n.as_f64() {
                    resolved.insert(col.clone(), f);
                }
            }
            Value::Bool(b) => {
                resolved.insert(col.clone(), if *b { 1.0 } else { 0.0 });
            }
            Value::String(s) if s.trim_start().starts_with('=') => {
                pending.push((col.clone(), s.clone()));
            }
            Value::String(s) => {
                if let Ok(f) = s.trim().parse::<f64>() {
                    resolved.insert(col.clone(), f);
                }
            }
            _ => {}
        }
    }
    // Iterate until no more formula columns resolve (max 8 passes prevents cycles).
    for _ in 0..8 {
        let mut progressed = false;
        pending.retain(|(col, expr)| {
            if let Ok(v) = eval_formula(expr, &resolved) {
                resolved.insert(col.clone(), v);
                progressed = true;
                false
            } else {
                true
            }
        });
        if !progressed || pending.is_empty() {
            break;
        }
    }
    resolved
}
