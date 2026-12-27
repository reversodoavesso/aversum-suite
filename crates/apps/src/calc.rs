//! Sums and conversions as people write them in Portuguese: `1.234,5 * 2`, `200 + 10%`, `raiz(2)`, `3 km em milhas`.
//! Pure: nothing leaves the machine. The calculator and the launcher both use it.

use std::fmt;

/// Longer than any sum typed by hand. It also bounds how deep the parentheses go.
const LONGEST: usize = 200;

#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    /// Nothing wrong so far: the end is missing.
    Unfinished,
    ByZero,
    /// Too large to write, or not a real number, such as the root of -1.
    NoAnswer,
    Unknown(String),
    /// Metres into kilograms.
    Mixed,
}

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Unfinished => f.write_str(t!("A conta está incompleta")),
            Self::ByZero => f.write_str(t!("Não existe divisão por zero")),
            Self::NoAnswer => f.write_str(t!("Esta conta não tem resultado")),
            Self::Unknown(what) => f.write_str(&tf!("Não entendi \"{what}\"")),
            Self::Mixed => f.write_str(t!("Estas unidades medem coisas diferentes")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Answer {
    pub value: f64,
    /// Of a conversion.
    pub unit: Option<&'static str>,
    /// Whether anything was worked out, and not only a number repeated.
    pub worked: bool,
}

impl fmt::Display for Answer {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&number(self.value, true))?;
        self.unit.map_or(Ok(()), |u| write!(f, " {u}"))
    }
}

/// What a launcher shows for a text that may not be a sum at all.
pub fn quick(text: &str) -> Option<String> {
    work_out(text).ok().filter(|a| a.worked).map(|a| a.to_string())
}

/// Whether the language writes `1,024.5`. Inside, numbers are as in Portuguese: `1.024,5`.
fn dotted() -> bool {
    !lang::is_native() && lang::dates::decimal() == "."
}

fn swap(text: &str) -> String {
    text.chars().map(|c| match c { '.' => ',', ',' => '.', c => c }).collect()
}

/// The key of the decimals.
pub fn mark() -> &'static str {
    if dotted() { "." } else { "," }
}

pub fn work_out(text: &str) -> Result<Answer, Why> {
    if text.len() > LONGEST {
        return Err(Why::NoAnswer);
    }
    let text = crate::fold(text);
    evaluate(&if dotted() { swap(&text) } else { text })
}

/// `text` is folded, with the numbers as in Portuguese.
fn evaluate(text: &str) -> Result<Answer, Why> {
    if let Some(answer) = convert(text) {
        return answer;
    }
    let mut p = Parser { tokens: read(text)?, at: 0, worked: false };
    let value = finite(p.sum()?.plain())?;
    match p.peek() {
        None => Ok(Answer { value, unit: None, worked: p.worked }),
        Some(t) => Err(Why::Unknown(t.to_string())),
    }
}

fn finite(v: f64) -> Result<f64, Why> {
    if v.is_finite() { Ok(v) } else { Err(Why::NoAnswer) }
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(f64),
    Word(String),
    Sign(char),
}

impl fmt::Display for Token {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Number(n) => f.write_str(&number(*n, true)),
            Self::Word(w) => f.write_str(w),
            Self::Sign(c) => write!(f, "{c}"),
        }
    }
}

fn read(text: &str) -> Result<Vec<Token>, Why> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let run = |keep: fn(char) -> bool| rest.find(|c| !keep(c)).unwrap_or(rest.len());
        let len = if c.is_ascii_digit() || matches!(c, '.' | ',') {
            let len = run(|c| c.is_ascii_digit() || matches!(c, '.' | ','));
            out.push(Token::Number(parse_number(&rest[..len]).ok_or_else(|| Why::Unknown(rest[..len].into()))?));
            len
        } else if c == 'π' || c == '√' {
            out.push(Token::Word(if c == 'π' { "pi" } else { "raiz" }.into()));
            c.len_utf8()
        } else if c.is_alphabetic() {
            let len = run(char::is_alphabetic);
            // "3 x 4" is how it is said and typed.
            out.push(if &rest[..len] == "x" { Token::Sign('*') } else { Token::Word(rest[..len].into()) });
            len
        } else {
            match c {
                '×' | '·' => out.push(Token::Sign('*')),
                '÷' | ':' => out.push(Token::Sign('/')),
                '−' | '–' => out.push(Token::Sign('-')),
                '²' => out.extend([Token::Sign('^'), Token::Number(2.)]),
                '³' => out.extend([Token::Sign('^'), Token::Number(3.)]),
                '+' | '-' | '*' | '/' | '^' | '%' | '(' | ')' | '!' => out.push(Token::Sign(c)),
                // A sum copied with its sign of equality.
                '=' if rest[1..].trim().is_empty() => {}
                c if c.is_whitespace() => {}
                c => return Err(Why::Unknown(c.into())),
            }
            c.len_utf8()
        };
        rest = &rest[len..];
    }
    Ok(out)
}

/// A comma starts the decimals and dots part the thousands. A dot that cannot part thousands, as in `2.5`, starts the decimals too.
fn parse_number(text: &str) -> Option<f64> {
    let grouped = |whole: &str| {
        let mut parts = whole.split('.');
        let first = parts.next().unwrap_or_default();
        whole.contains('.') && (1..=3).contains(&first.len()) && first != "0" && parts.all(|p| p.len() == 3)
    };
    let plain = match text.split_once(',') {
        Some((whole, decimals)) if !decimals.contains(['.', ',']) => {
            if whole.contains('.') && !grouped(whole) {
                return None;
            }
            format!("{}.{decimals}", whole.replace('.', ""))
        }
        Some(_) => return None,
        None if grouped(text) => text.replace('.', ""),
        None => text.into(),
    };
    plain.parse().ok()
}

/// A value, and whether it was written as a percentage: `200 + 10%` adds a tenth of 200.
#[derive(Clone, Copy)]
struct Value(f64, bool);

impl Value {
    fn plain(self) -> f64 {
        if self.1 { self.0 / 100. } else { self.0 }
    }
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    worked: bool,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn sign(&mut self, wanted: &[char]) -> Option<char> {
        match self.peek() {
            Some(Token::Sign(c)) if wanted.contains(c) => {
                let c = *c;
                self.at += 1;
                Some(c)
            }
            _ => None,
        }
    }

    fn sum(&mut self) -> Result<Value, Why> {
        let mut v = self.product()?;
        while let Some(op) = self.sign(&['+', '-']) {
            self.worked = true;
            let w = self.product()?;
            let left = v.plain();
            let mut right = if w.1 { left * w.0 / 100. } else { w.0 };
            if op == '-' {
                right = -right;
            }
            let r = left + right;
            // What is left of two numbers that cancel out is rounding: 0,1+0,2-0,3 is 0.
            v = Value(if r.abs() < 1e-12 * left.abs().max(right.abs()) { 0. } else { r }, false);
        }
        Ok(v)
    }

    fn product(&mut self) -> Result<Value, Why> {
        let mut v = self.signed()?;
        loop {
            let op = match self.peek() {
                Some(Token::Sign(c @ ('*' | '/'))) => *c,
                // "10% de 200"
                Some(Token::Word(w)) if w == "de" && v.1 => '*',
                // "2(3+1)", "2 pi"
                Some(Token::Sign('(') | Token::Word(_)) => {
                    self.worked = true;
                    v = Value(v.plain() * self.power()?.plain(), false);
                    continue;
                }
                _ => return Ok(v),
            };
            self.at += 1;
            self.worked = true;
            let w = self.signed()?.plain();
            if op == '/' && w == 0. {
                return Err(Why::ByZero);
            }
            v = Value(if op == '*' { v.plain() * w } else { v.plain() / w }, false);
        }
    }

    /// The sign is weaker than the power: -2^2 is -4.
    fn signed(&mut self) -> Result<Value, Why> {
        match self.sign(&['+', '-']) {
            Some(op) => self.signed().map(|v| if op == '-' { Value(-v.0, v.1) } else { v }),
            None => self.power(),
        }
    }

    fn power(&mut self) -> Result<Value, Why> {
        let v = self.after()?;
        if self.sign(&['^']).is_none() {
            return Ok(v);
        }
        self.worked = true;
        // From the right: 2^3^2 is 2^9.
        let w = self.signed()?.plain();
        if v.plain() == 0. && w < 0. {
            return Err(Why::ByZero);
        }
        finite(v.plain().powf(w)).map(|v| Value(v, false))
    }

    fn after(&mut self) -> Result<Value, Why> {
        let mut v = self.value()?;
        while let Some(op) = self.sign(&['%', '!']) {
            self.worked = true;
            v = if op == '%' { Value(v.plain(), true) } else { Value(factorial(v.plain())?, false) };
        }
        Ok(v)
    }

    fn value(&mut self) -> Result<Value, Why> {
        let token = self.peek().cloned().ok_or(Why::Unfinished)?;
        self.at += 1;
        let value = match token {
            Token::Number(n) => n,
            Token::Sign('(') => {
                let v = self.sum()?;
                match self.sign(&[')']) {
                    Some(_) => return Ok(Value(v.plain(), false)),
                    None => return Err(self.peek().map_or(Why::Unfinished, |t| Why::Unknown(t.to_string()))),
                }
            }
            Token::Sign(c) => return Err(Why::Unknown(c.into())),
            Token::Word(w) if w == "pi" => std::f64::consts::PI,
            Token::Word(w) if w == "e" => std::f64::consts::E,
            Token::Word(w) => {
                let f = function(&w).ok_or(Why::Unknown(w))?;
                self.worked = true;
                // `sen(30)^2` is the square of the sine, and not the sine of a square.
                let of = if self.peek() == Some(&Token::Sign('(')) { self.value()? } else { self.power()? };
                finite(f(of.plain()))?
            }
        };
        Ok(Value(value, false))
    }
}

/// Angles are in degrees.
fn function(name: &str) -> Option<fn(f64) -> f64> {
    /// Leaves out the dust of a pi that is not exact: the sine of 180 is 0.
    fn dust(v: f64) -> f64 {
        (v * 1e15).round() / 1e15
    }
    Some(match name {
        "raiz" | "sqrt" => f64::sqrt,
        "sen" | "sin" => |v| dust(v.to_radians().sin()),
        "cos" => |v| dust(v.to_radians().cos()),
        // Has no value at 90 degrees, nor at every half turn from there.
        "tan" | "tg" => |v| if dust(v.to_radians().cos()) == 0. { f64::NAN } else { dust(v.to_radians().tan()) },
        "ln" => f64::ln,
        "log" => f64::log10,
        "abs" => f64::abs,
        _ => return None,
    })
}

fn factorial(v: f64) -> Result<f64, Why> {
    // 171! is more than a number can hold.
    if v < 0. || v.fract() != 0. || v > 170. {
        return Err(Why::NoAnswer);
    }
    Ok((1..=v as u32).map(f64::from).product())
}

/// Twelve digits that count, without zeros at the end. `groups` parts the thousands.
pub fn number(v: f64, groups: bool) -> String {
    let text = native_number(v, groups);
    if dotted() { swap(&text) } else { text }
}

fn native_number(v: f64, groups: bool) -> String {
    if v == 0. {
        return "0".into();
    }
    if !(1e-9..1e15).contains(&v.abs()) {
        let text = format!("{v:.11e}");
        let (digits, power) = text.split_once('e').unwrap_or((&text, "0"));
        let digits = digits.trim_end_matches('0').trim_end_matches('.').replace('.', ",");
        // Written so that it can be read back.
        return format!("{digits}*10^{power}");
    }
    let decimals = (11 - v.abs().log10().floor() as i32).clamp(0, 30) as usize;
    let text = format!("{v:.decimals$}");
    let (whole, decimals) = text.split_once('.').unwrap_or((&text, ""));
    let (sign, digits) = whole.strip_prefix('-').map_or(("", whole), |d| ("-", d));
    let mut out = String::from(sign);
    for (i, c) in digits.chars().enumerate() {
        if groups && i > 0 && (digits.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    let decimals = decimals.trim_end_matches('0');
    if !decimals.is_empty() {
        out.push(',');
        out.push_str(decimals);
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Length,
    Mass,
    Volume,
    Area,
    Speed,
    Time,
    Data,
    Heat,
}

struct Unit {
    kind: Kind,
    /// How it is written in an answer.
    sign: &'static str,
    /// Folded: lower case, no accents.
    names: &'static [&'static str],
    /// How many of the first unit of its kind it is worth.
    worth: f64,
    /// Where its zero is, for temperatures.
    zero: f64,
}

const fn unit(kind: Kind, sign: &'static str, worth: f64, names: &'static [&'static str]) -> Unit {
    Unit { kind, sign, names, worth, zero: 0. }
}

const UNITS: &[Unit] = &[
    unit(Kind::Length, "m", 1., &["m", "metro", "metros"]),
    unit(Kind::Length, "km", 1e3, &["km", "quilometro", "quilometros"]),
    unit(Kind::Length, "cm", 1e-2, &["cm", "centimetro", "centimetros"]),
    unit(Kind::Length, "mm", 1e-3, &["mm", "milimetro", "milimetros"]),
    unit(Kind::Length, "milhas", 1609.344, &["mi", "milha", "milhas"]),
    unit(Kind::Length, "milhas náuticas", 1852., &["nmi", "milha nautica", "milhas nauticas"]),
    unit(Kind::Length, "pol", 0.0254, &["pol", "in", "polegada", "polegadas"]),
    unit(Kind::Length, "pés", 0.3048, &["ft", "pe", "pes"]),
    unit(Kind::Length, "jardas", 0.9144, &["yd", "jarda", "jardas"]),
    unit(Kind::Mass, "g", 1., &["g", "grama", "gramas"]),
    unit(Kind::Mass, "kg", 1e3, &["kg", "quilo", "quilos", "quilograma", "quilogramas"]),
    unit(Kind::Mass, "mg", 1e-3, &["mg", "miligrama", "miligramas"]),
    unit(Kind::Mass, "t", 1e6, &["t", "tonelada", "toneladas"]),
    unit(Kind::Mass, "libras", 453.59237, &["lb", "lbs", "libra", "libras"]),
    unit(Kind::Mass, "onças", 28.349523125, &["oz", "onca", "oncas"]),
    unit(Kind::Mass, "arrobas", 15e3, &["arroba", "arrobas"]),
    unit(Kind::Volume, "L", 1., &["l", "litro", "litros"]),
    unit(Kind::Volume, "ml", 1e-3, &["ml", "mililitro", "mililitros"]),
    unit(Kind::Volume, "m³", 1e3, &["m3", "m³", "metro cubico", "metros cubicos"]),
    unit(Kind::Volume, "galões", 3.785411784, &["gal", "galao", "galoes"]),
    unit(Kind::Area, "m²", 1., &["m2", "m²", "metro quadrado", "metros quadrados"]),
    unit(Kind::Area, "km²", 1e6, &["km2", "km²", "quilometro quadrado", "quilometros quadrados"]),
    unit(Kind::Area, "ha", 1e4, &["ha", "hectare", "hectares"]),
    unit(Kind::Area, "acres", 4046.8564224, &["acre", "acres"]),
    unit(Kind::Area, "pés²", 0.09290304, &["ft2", "ft²", "pes quadrados"]),
    unit(Kind::Speed, "m/s", 1., &["m/s"]),
    unit(Kind::Speed, "km/h", 1. / 3.6, &["km/h", "kmh"]),
    unit(Kind::Speed, "mph", 0.44704, &["mph", "mi/h"]),
    unit(Kind::Speed, "nós", 1852. / 3600., &["no", "nos"]),
    unit(Kind::Time, "s", 1., &["s", "segundo", "segundos"]),
    unit(Kind::Time, "min", 60., &["min", "minuto", "minutos"]),
    unit(Kind::Time, "h", 3600., &["h", "hora", "horas"]),
    unit(Kind::Time, "dias", 86400., &["dia", "dias"]),
    unit(Kind::Time, "semanas", 604800., &["semana", "semanas"]),
    unit(Kind::Data, "bytes", 1., &["b", "byte", "bytes"]),
    unit(Kind::Data, "KB", 1024., &["kb"]),
    unit(Kind::Data, "MB", 1048576., &["mb"]),
    unit(Kind::Data, "GB", 1073741824., &["gb"]),
    unit(Kind::Data, "TB", 1099511627776., &["tb"]),
    unit(Kind::Heat, "°C", 1., &["c", "°c", "celsius", "graus", "graus celsius"]),
    Unit { kind: Kind::Heat, sign: "°F", names: &["f", "°f", "fahrenheit", "graus fahrenheit"], worth: 5. / 9., zero: -160. / 9. },
    Unit { kind: Kind::Heat, sign: "K", names: &["k", "kelvin"], worth: 1., zero: -273.15 },
];

fn find(name: &str) -> Option<&'static Unit> {
    UNITS.iter().find(|u| u.names.contains(&name))
}

/// "3 km em milhas". `None` when the text is not a conversion.
fn convert(text: &str) -> Option<Result<Answer, Why>> {
    let (from, to) = [" em ", " para ", " in ", " to "].iter().find_map(|w| text.rsplit_once(w))?;
    let to = find(to.trim())?;
    let from = from.trim();
    // The unit is what follows the last digit, sign or parenthesis. "m2" ends in a digit of its own.
    let (amount, from) = from.char_indices().map(|(i, _)| from.split_at(i)).find_map(|(amount, name)| {
        let bound = amount.ends_with(|c: char| c.is_ascii_digit() || c.is_whitespace() || c == ')');
        find(name.trim()).filter(|_| bound).map(|u| (amount, u))
    })?;
    if from.kind != to.kind {
        return Some(Err(Why::Mixed));
    }
    Some(evaluate(amount).and_then(|a| {
        let value = finite((a.value * from.worth + from.zero - to.zero) / to.worth)?;
        // The zeros of the scales are not exact: 32 °F is 0 °C.
        Ok(Answer { value: if value.abs() < 1e-12 { 0. } else { value }, unit: Some(to.sign), worked: true })
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(text: &str) -> String {
        work_out(text).map_or_else(|e| format!("{e:?}"), |a| a.to_string())
    }

    #[test]
    fn sums() {
        for (text, expected) in [
            ("2+2*3", "8"),
            ("(2+2)*3", "12"),
            (" 10 / 4 =", "2,5"),
            ("10-2-3", "5"),
            ("2--3", "5"),
            ("0,1+0,2-0,3", "0"),
            ("1/3", "0,333333333333"),
            ("7 × 6 ÷ 2", "21"),
            ("3 x 4", "12"),
            ("-2^2", "-4"),
            ("2^3^2", "512"),
            ("2^-1", "0,5"),
            ("5²", "25"),
            ("5!", "120"),
            ("2(3+1)", "8"),
            ("2 pi", "6,28318530718"),
            ("raiz(16)+1", "5"),
            ("√9", "3"),
            ("sen(30)", "0,5"),
            ("sen 180", "0"),
            ("sen(30)^2", "0,25"),
            ("log(1000)", "3"),
            ("-12345,5", "-12.345,5"),
        ] {
            assert_eq!(answer(text), expected, "{text}");
        }
    }

    #[test]
    fn a_percentage_is_of_what_stands_before_it() {
        assert_eq!(answer("200+10%"), "220");
        assert_eq!(answer("200-10%"), "180");
        assert_eq!(answer("200*10%"), "20");
        assert_eq!(answer("10% de 200"), "20");
        assert_eq!(answer("50%"), "0,5");
    }

    #[test]
    fn numbers_are_read_as_they_are_written_here() {
        assert_eq!(answer("1.234,5*2"), "2.469");
        assert_eq!(answer("1.000*2"), "2.000");
        assert_eq!(answer("1.000.000/2"), "500.000");
        assert_eq!(answer("2.5*2"), "5");
        assert_eq!(answer("0.125*2"), "0,25");
        for wrong in ["1,2,3", "1.23.4", "12.34,5"] {
            assert!(matches!(work_out(wrong), Err(Why::Unknown(_))), "{wrong}");
        }
    }

    #[test]
    fn what_cannot_be_worked_out_says_why() {
        assert_eq!(work_out("1/0"), Err(Why::ByZero));
        assert_eq!(work_out("0^-1"), Err(Why::ByZero));
        assert_eq!(work_out("tan(90)"), Err(Why::NoAnswer));
        assert_eq!(work_out("raiz(-1)"), Err(Why::NoAnswer));
        assert_eq!(work_out("171!"), Err(Why::NoAnswer));
        assert_eq!(work_out("2+"), Err(Why::Unfinished));
        assert_eq!(work_out("(2+3"), Err(Why::Unfinished));
        assert_eq!(work_out(""), Err(Why::Unfinished));
        assert_eq!(work_out("2+3)"), Err(Why::Unknown(")".into())));
        assert_eq!(work_out("2 3"), Err(Why::Unknown("3".into())));
        assert_eq!(work_out("banana"), Err(Why::Unknown("banana".into())));
        assert_eq!(work_out(&"(".repeat(10_000)), Err(Why::NoAnswer));
        assert!(work_out(&"(".repeat(LONGEST)).is_err());
    }

    #[test]
    fn units() {
        for (text, expected) in [
            ("3 km em m", "3.000 m"),
            ("10 milhas em km", "16,09344 km"),
            ("100 f em c", "37,7777777778 °C"),
            ("32 f em c", "0 °C"),
            ("0 c em k", "273,15 K"),
            ("-40 c em f", "-40 °F"),
            ("100 m2 em pés quadrados", "1.076,39104167 pés²"),
            ("(1+1) h em min", "120 min"),
            ("90 km/h em m/s", "25 m/s"),
            ("1 gb em mb", "1.024 MB"),
            ("2kg para libras", "4,4092452437 libras"),
        ] {
            assert_eq!(answer(text), expected, "{text}");
        }
        assert_eq!(work_out("3 km em kg"), Err(Why::Mixed));
    }

    #[test]
    fn an_answer_can_be_used_again() {
        for v in [1234567.891, -0.25, 3.5e20, 1.25e-12] {
            let read = work_out(&number(v, true)).unwrap().value;
            assert!((read - v).abs() <= v.abs() * 1e-10, "{v} became {read}");
        }
    }

    #[test]
    fn a_launcher_is_not_interrupted_by_names() {
        for text in ["notepad", "42", "7-zip", "e", "pi", "foto em casa", "2024 relatório", ""] {
            assert_eq!(quick(text), None, "{text}");
        }
        assert_eq!(quick("12*12").as_deref(), Some("144"));
        assert_eq!(quick("5 km em m").as_deref(), Some("5.000 m"));
    }
}
