//! Pure-Rust LaTeX math expression parser and SVG box-layout renderer.
//!
//! Renders inline and display equations (fractions, roots, superscripts/subscripts, big operators,
//! matrices, cases, accents, Greek letters, blackboard bold, and common math symbols) to crisp SVG
//! with zero external runtime dependencies.

use crate::model::xml_escape;

#[derive(Clone, Debug)]
enum Node {
    Seq(Vec<Node>),
    Text(String, bool), // (text, italic)
    Frac(Box<Node>, Box<Node>),
    Sqrt(Option<Box<Node>>, Box<Node>),
    Script { base: Box<Node>, sub: Option<Box<Node>>, sup: Option<Box<Node>>, limits: bool },
    Accent(Box<Node>, &'static str),
    Overline(Box<Node>),
    Underline(Box<Node>),
    Delim { left: String, right: String, body: Box<Node> },
    Matrix { left: &'static str, right: &'static str, rows: Vec<Vec<Node>> },
    Space(f32),
}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.bump();
        }
    }

    fn parse_seq(&mut self, stop: Option<char>) -> Node {
        let mut items = Vec::new();
        loop {
            self.skip_ws();
            let Some(ch) = self.peek() else { break };
            if stop == Some(ch) {
                self.bump();
                break;
            }
            if ch == '\\' && (self.src[self.pos..].starts_with("\\end{") || self.src[self.pos..].starts_with("\\right")) {
                break;
            }
            if let Some(node) = self.parse_atom() {
                items.push(node);
            } else {
                break;
            }
        }
        if items.len() == 1 { items.pop().unwrap() } else { Node::Seq(items) }
    }

    fn parse_group(&mut self) -> Node {
        self.skip_ws();
        if self.peek() == Some('{') {
            self.bump();
            self.parse_seq(Some('}'))
        } else {
            self.parse_atom_no_script().unwrap_or_else(|| Node::Text(String::new(), false))
        }
    }

    fn parse_optional(&mut self) -> Option<Node> {
        self.skip_ws();
        if self.peek() == Some('[') {
            self.bump();
            Some(self.parse_seq(Some(']')))
        } else {
            None
        }
    }

    fn read_cmd(&mut self) -> String {
        let mut name = String::new();
        if let Some(ch) = self.peek() {
            if ch.is_ascii_alphabetic() {
                while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
                    name.push(self.bump().unwrap());
                }
            } else {
                name.push(self.bump().unwrap());
            }
        }
        name
    }

    fn read_braced_raw(&mut self) -> String {
        self.skip_ws();
        if self.peek() != Some('{') {
            return self.bump().map(|c| c.to_string()).unwrap_or_default();
        }
        self.bump();
        let mut depth = 1;
        let mut out = String::new();
        while let Some(ch) = self.bump() {
            match ch {
                '{' => {
                    depth += 1;
                    out.push(ch);
                }
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    out.push(ch);
                }
                _ => out.push(ch),
            }
        }
        out
    }

    fn is_big_op(n: &Node) -> bool {
        matches!(n, Node::Text(s, _) if matches!(s.as_str(), "∑" | "∏" | "∫" | "∬" | "∭" | "∮" | "⋃" | "⋂" | "lim" | "max" | "min" | "sup" | "inf"))
    }

    fn parse_atom(&mut self) -> Option<Node> {
        let base = self.parse_atom_no_script()?;
        let mut sub = None;
        let mut sup = None;
        loop {
            self.skip_ws();
            match self.peek() {
                Some('_') => {
                    self.bump();
                    sub = Some(Box::new(self.parse_group()));
                }
                Some('^') => {
                    self.bump();
                    sup = Some(Box::new(self.parse_group()));
                }
                _ => break,
            }
        }
        if sub.is_some() || sup.is_some() {
            let limits = Self::is_big_op(&base);
            Some(Node::Script { base: Box::new(base), sub, sup, limits })
        } else {
            Some(base)
        }
    }

    fn parse_atom_no_script(&mut self) -> Option<Node> {
        self.skip_ws();
        let ch = self.peek()?;
        match ch {
            '{' => {
                self.bump();
                Some(self.parse_seq(Some('}')))
            }
            '\\' => {
                self.bump();
                let cmd = self.read_cmd();
                Some(self.parse_command(&cmd))
            }
            '}' | ']' | '&' => {
                self.bump();
                None
            }
            'a'..='z' | 'A'..='Z' => {
                self.bump();
                Some(Node::Text(ch.to_string(), true))
            }
            '-' => {
                self.bump();
                Some(Node::Text("−".into(), false))
            }
            _ => {
                self.bump();
                Some(Node::Text(ch.to_string(), false))
            }
        }
    }

    fn parse_command(&mut self, cmd: &str) -> Node {
        match cmd {
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let num = self.parse_group();
                let den = self.parse_group();
                Node::Frac(Box::new(num), Box::new(den))
            }
            "binom" | "dbinom" | "tbinom" => {
                let top = self.parse_group();
                let bot = self.parse_group();
                Node::Delim { left: "(".into(), right: ")".into(), body: Box::new(Node::Matrix { left: "", right: "", rows: vec![vec![top], vec![bot]] }) }
            }
            "sqrt" => {
                let idx = self.parse_optional().map(Box::new);
                let body = Box::new(self.parse_group());
                Node::Sqrt(idx, body)
            }
            "text" | "textrm" | "mathrm" | "operatorname" | "mathbf" | "textbf" | "mathsf" | "mathtt" => {
                let raw = self.read_braced_raw();
                Node::Text(raw, false)
            }
            "mathit" | "textit" => {
                let raw = self.read_braced_raw();
                Node::Text(raw, true)
            }
            "mathbb" => {
                let raw = self.read_braced_raw();
                let mapped: String = raw
                    .chars()
                    .map(|c| match c {
                        'R' => 'ℝ', 'N' => 'ℕ', 'Z' => 'ℤ', 'Q' => 'ℚ', 'C' => 'ℂ', 'P' => 'ℙ', 'E' => '𝔼', 'F' => '𝔽',
                        other => other,
                    })
                    .collect();
                Node::Text(mapped, false)
            }
            "mathcal" => Node::Text(self.read_braced_raw(), true),
            "hat" | "widehat" => Node::Accent(Box::new(self.parse_group()), "^"),
            "bar" => Node::Accent(Box::new(self.parse_group()), "¯"),
            "vec" | "overrightarrow" => Node::Accent(Box::new(self.parse_group()), "→"),
            "tilde" | "widetilde" => Node::Accent(Box::new(self.parse_group()), "~"),
            "dot" => Node::Accent(Box::new(self.parse_group()), "˙"),
            "ddot" => Node::Accent(Box::new(self.parse_group()), "¨"),
            "overline" => Node::Overline(Box::new(self.parse_group())),
            "underline" => Node::Underline(Box::new(self.parse_group())),
            "left" => {
                self.skip_ws();
                let left = self.read_delim();
                let body = self.parse_seq(None);
                let right = if self.src[self.pos..].starts_with("\\right") {
                    self.pos += 6;
                    self.skip_ws();
                    self.read_delim()
                } else {
                    String::new()
                };
                Node::Delim { left, right, body: Box::new(body) }
            }
            "begin" => self.parse_env(),
            "quad" => Node::Space(16.),
            "qquad" => Node::Space(28.),
            "," => Node::Space(3.),
            ";" => Node::Space(5.),
            ":" => Node::Space(4.),
            "!" => Node::Space(0.),
            " " => Node::Space(5.),
            "\\" => Node::Space(4.),
            other => {
                if let Some(sym) = symbol(other) {
                    Node::Text(sym.into(), false)
                } else {
                    Node::Text(other.to_owned(), false)
                }
            }
        }
    }

    fn read_delim(&mut self) -> String {
        if self.peek() == Some('.') {
            self.bump();
            return String::new();
        }
        if self.peek() == Some('\\') {
            self.bump();
            let c = self.read_cmd();
            return match c.as_str() {
                "{" => "{".into(),
                "}" => "}".into(),
                "|" => "‖".into(),
                "langle" => "⟨".into(),
                "rangle" => "⟩".into(),
                "lfloor" => "⌊".into(),
                "rfloor" => "⌋".into(),
                "lceil" => "⌈".into(),
                "rceil" => "⌉".into(),
                _ => c,
            };
        }
        self.bump().map(|c| c.to_string()).unwrap_or_default()
    }

    fn parse_env(&mut self) -> Node {
        let env = self.read_braced_raw();
        let end_tag = format!("\\end{{{env}}}");
        let start = self.pos;
        let (body, next_pos) = match self.src[start..].find(&end_tag) {
            Some(off) => (&self.src[start..start + off], start + off + end_tag.len()),
            None => (&self.src[start..], self.src.len()),
        };
        self.pos = next_pos;
        let rows: Vec<Vec<Node>> = body
            .split("\\\\")
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(|row| row.split('&').map(|cell| Parser::new(cell.trim()).parse_seq(None)).collect())
            .collect();
        let (left, right) = match env.as_str() {
            "pmatrix" => ("(", ")"),
            "bmatrix" => ("[", "]"),
            "Bmatrix" => ("{", "}"),
            "vmatrix" => ("|", "|"),
            "Vmatrix" => ("‖", "‖"),
            "cases" => ("{", ""),
            _ => ("", ""),
        };
        Node::Matrix { left, right, rows }
    }
}

fn symbol(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        // Greek lowercase
        "alpha" => "α", "beta" => "β", "gamma" => "γ", "delta" => "δ", "epsilon" | "varepsilon" => "ε",
        "zeta" => "ζ", "eta" => "η", "theta" | "vartheta" => "θ", "iota" => "ι", "kappa" => "κ",
        "lambda" => "λ", "mu" => "μ", "nu" => "ν", "xi" => "ξ", "pi" | "varpi" => "π",
        "rho" | "varrho" => "ρ", "sigma" | "varsigma" => "σ", "tau" => "τ", "upsilon" => "υ",
        "phi" | "varphi" => "φ", "chi" => "χ", "psi" => "ψ", "omega" => "ω",
        // Greek uppercase
        "Gamma" => "Γ", "Delta" => "Δ", "Theta" => "Θ", "Lambda" => "Λ", "Xi" => "Ξ",
        "Pi" => "Π", "Sigma" => "Σ", "Upsilon" => "Υ", "Phi" => "Φ", "Psi" => "Ψ", "Omega" => "Ω",
        // Operators & relations
        "sum" => "∑", "prod" => "∏", "int" => "∫", "iint" => "∬", "iiint" => "∭", "oint" => "∮",
        "bigcup" => "⋃", "bigcap" => "⋂", "cup" => "∪", "cap" => "∩", "setminus" => "∖",
        "infty" => "∞", "partial" => "∂", "nabla" => "∇", "pm" => "±", "mp" => "∓",
        "times" => "×", "cdot" => "·", "div" => "÷", "ast" => "∗", "star" => "⋆", "circ" => "∘", "bullet" => "•",
        "leq" | "le" => "≤", "geq" | "ge" => "≥", "neq" | "ne" => "≠", "approx" => "≈", "equiv" => "≡",
        "sim" => "∼", "simeq" => "≃", "cong" => "≅", "propto" => "∝", "ll" => "≪", "gg" => "≫",
        "in" => "∈", "notin" => "∉", "ni" => "∋", "subset" => "⊂", "supset" => "⊃",
        "subseteq" => "⊆", "supseteq" => "⊇", "emptyset" | "varnothing" => "∅",
        "forall" => "∀", "exists" => "∃", "nexists" => "∄", "neg" | "lnot" => "¬",
        "land" | "wedge" => "∧", "lor" | "vee" => "∨", "oplus" => "⊕", "otimes" => "⊗",
        "to" | "rightarrow" => "→", "leftarrow" => "←", "leftrightarrow" => "↔",
        "Rightarrow" | "implies" => "⇒", "Leftarrow" => "⇐", "Leftrightarrow" | "iff" => "⇔",
        "mapsto" => "↦", "uparrow" => "↑", "downarrow" => "↓",
        "cdots" => "⋯", "ldots" | "dots" => "…", "vdots" => "⋮", "ddots" => "⋱",
        "angle" => "∠", "perp" => "⊥", "parallel" => "∥", "hbar" => "ℏ", "ell" => "ℓ", "Re" => "ℜ", "Im" => "ℑ",
        "lim" => "lim", "sin" => "sin", "cos" => "cos", "tan" => "tan", "cot" => "cot", "sec" => "sec", "csc" => "csc",
        "arcsin" => "arcsin", "arccos" => "arccos", "arctan" => "arctan",
        "sinh" => "sinh", "cosh" => "cosh", "tanh" => "tanh",
        "log" => "log", "ln" => "ln", "exp" => "exp", "det" => "det", "dim" => "dim", "ker" => "ker",
        "max" => "max", "min" => "min", "sup" => "sup", "inf" => "inf", "arg" => "arg", "gcd" => "gcd", "mod" => "mod",
        "{" => "{", "}" => "}", "%" => "%", "$" => "$", "&" => "&", "#" => "#", "_" => "_",
        _ => return None,
    })
}

struct Rendered {
    w: f32,
    ascent: f32,
    descent: f32,
    draw: Box<dyn Fn(f32, f32, &mut String)>,
}

fn layout(node: &Node, size: f32, color: &str) -> Rendered {
    match node {
        Node::Space(w) => {
            let w = *w * (size / 18.);
            Rendered { w, ascent: size * 0.6, descent: 0., draw: Box::new(|_, _, _| {}) }
        }
        Node::Text(text, italic) => {
            if text.is_empty() {
                return Rendered { w: 0., ascent: size * 0.6, descent: size * 0.2, draw: Box::new(|_, _, _| {}) };
            }
            let big = matches!(text.as_str(), "∑" | "∏" | "∫" | "∬" | "∭" | "∮" | "⋃" | "⋂");
            let fs = if big { size * 1.45 } else { size };
            let char_w = if big { fs * 0.68 } else { fs * 0.56 };
            let w = text.chars().count() as f32 * char_w;
            let t = text.clone();
            let c = color.to_owned();
            let it = *italic;
            Rendered {
                w,
                ascent: fs * 0.72,
                descent: fs * 0.24,
                draw: Box::new(move |x, base, out| {
                    let style = if it { r#" font-style="italic""# } else { "" };
                    out.push_str(&format!(
                        r#"<text x="{x:.1}" y="{base:.1}" font-size="{fs:.1}"{style} fill="{c}">{}</text>"#,
                        xml_escape(&t)
                    ));
                }),
            }
        }
        Node::Seq(items) => {
            let parts: Vec<Rendered> = items.iter().map(|i| layout(i, size, color)).collect();
            let w = parts.iter().map(|p| p.w + 1.2).sum::<f32>();
            let ascent = parts.iter().map(|p| p.ascent).fold(size * 0.6, f32::max);
            let descent = parts.iter().map(|p| p.descent).fold(size * 0.2, f32::max);
            Rendered {
                w,
                ascent,
                descent,
                draw: Box::new(move |x, base, out| {
                    let mut cx = x;
                    for p in &parts {
                        (p.draw)(cx, base, out);
                        cx += p.w + 1.2;
                    }
                }),
            }
        }
        Node::Frac(num, den) => {
            let inner = size * 0.84;
            let rn = layout(num, inner, color);
            let rd = layout(den, inner, color);
            let w = rn.w.max(rd.w) + 8.;
            let axis = size * 0.28;
            let ascent = axis + 4. + rn.ascent + rn.descent;
            let descent = (4. + rd.ascent + rd.descent - axis).max(size * 0.3);
            let c = color.to_owned();
            Rendered {
                w,
                ascent,
                descent,
                draw: Box::new(move |x, base, out| {
                    let ly = base - axis;
                    out.push_str(&format!(r#"<line x1="{:.1}" y1="{ly:.1}" x2="{:.1}" y2="{ly:.1}" stroke="{c}" stroke-width="1.2"/>"#, x + 1., x + w - 1.));
                    (rn.draw)(x + (w - rn.w) / 2., ly - 4. - rn.descent, out);
                    (rd.draw)(x + (w - rd.w) / 2., ly + 4. + rd.ascent, out);
                }),
            }
        }
        Node::Sqrt(idx, body) => {
            let rb = layout(body, size, color);
            let ri = idx.as_ref().map(|i| layout(i, size * 0.56, color));
            let iw = ri.as_ref().map_or(0., |r| r.w + 2.);
            let rad_w = 10.;
            let w = iw + rad_w + rb.w + 4.;
            let top_pad = 4.;
            let ascent = rb.ascent + top_pad;
            let descent = rb.descent;
            let c = color.to_owned();
            Rendered {
                w,
                ascent,
                descent,
                draw: Box::new(move |x, base, out| {
                    let top_y = base - rb.ascent - 2.;
                    let bot_y = base + rb.descent * 0.6;
                    if let Some(r) = &ri {
                        (r.draw)(x, base - rb.ascent * 0.45, out);
                    }
                    let sx = x + iw;
                    out.push_str(&format!(
                        r#"<path d="M {sx:.1} {:.1} L {:.1} {bot_y:.1} L {:.1} {top_y:.1} L {:.1} {top_y:.1}" fill="none" stroke="{c}" stroke-width="1.25"/>"#,
                        base - rb.ascent * 0.25,
                        sx + 4.,
                        sx + rad_w,
                        x + w - 1.
                    ));
                    (rb.draw)(sx + rad_w + 1., base, out);
                }),
            }
        }
        Node::Script { base, sub, sup, limits } => {
            let rb = layout(base, size, color);
            let ss = size * 0.68;
            let rsub = sub.as_ref().map(|n| layout(n, ss, color));
            let rsup = sup.as_ref().map(|n| layout(n, ss, color));
            if *limits {
                let w = rb.w.max(rsub.as_ref().map_or(0., |r| r.w)).max(rsup.as_ref().map_or(0., |r| r.w)) + 2.;
                let sup_h = rsup.as_ref().map_or(0., |r| r.ascent + r.descent + 2.);
                let sub_h = rsub.as_ref().map_or(0., |r| r.ascent + r.descent + 2.);
                Rendered {
                    w,
                    ascent: rb.ascent + sup_h,
                    descent: rb.descent + sub_h,
                    draw: Box::new(move |x, baseline, out| {
                        (rb.draw)(x + (w - rb.w) / 2., baseline, out);
                        if let Some(r) = &rsup {
                            (r.draw)(x + (w - r.w) / 2., baseline - rb.ascent - 2. - r.descent, out);
                        }
                        if let Some(r) = &rsub {
                            (r.draw)(x + (w - r.w) / 2., baseline + rb.descent + 2. + r.ascent, out);
                        }
                    }),
                }
            } else {
                let sw = rsub.as_ref().map_or(0., |r| r.w).max(rsup.as_ref().map_or(0., |r| r.w));
                let ascent = rsup.as_ref().map_or(rb.ascent, |r| rb.ascent.max(rb.ascent * 0.55 + r.ascent + r.descent * 0.2));
                let descent = rsub.as_ref().map_or(rb.descent, |r| rb.descent.max(rb.descent * 0.4 + r.ascent * 0.6 + r.descent));
                Rendered {
                    w: rb.w + sw + 1.,
                    ascent,
                    descent,
                    draw: Box::new(move |x, baseline, out| {
                        (rb.draw)(x, baseline, out);
                        if let Some(r) = &rsup {
                            (r.draw)(x + rb.w + 0.5, baseline - rb.ascent * 0.55, out);
                        }
                        if let Some(r) = &rsub {
                            (r.draw)(x + rb.w + 0.5, baseline + size * 0.28, out);
                        }
                    }),
                }
            }
        }
        Node::Accent(body, mark) => {
            let rb = layout(body, size, color);
            let m = *mark;
            let c = color.to_owned();
            Rendered {
                w: rb.w,
                ascent: rb.ascent + size * 0.35,
                descent: rb.descent,
                draw: Box::new(move |x, base, out| {
                    (rb.draw)(x, base, out);
                    out.push_str(&format!(
                        r#"<text x="{:.1}" y="{:.1}" font-size="{:.1}" text-anchor="middle" fill="{c}">{m}</text>"#,
                        x + rb.w / 2.,
                        base - rb.ascent + 1.,
                        size * 0.72
                    ));
                }),
            }
        }
        Node::Overline(body) => {
            let rb = layout(body, size, color);
            let c = color.to_owned();
            Rendered {
                w: rb.w,
                ascent: rb.ascent + 4.,
                descent: rb.descent,
                draw: Box::new(move |x, base, out| {
                    let y = base - rb.ascent - 1.5;
                    out.push_str(&format!(r#"<line x1="{x:.1}" y1="{y:.1}" x2="{:.1}" y2="{y:.1}" stroke="{c}" stroke-width="1.1"/>"#, x + rb.w));
                    (rb.draw)(x, base, out);
                }),
            }
        }
        Node::Underline(body) => {
            let rb = layout(body, size, color);
            let c = color.to_owned();
            Rendered {
                w: rb.w,
                ascent: rb.ascent,
                descent: rb.descent + 4.,
                draw: Box::new(move |x, base, out| {
                    let y = base + rb.descent + 1.5;
                    out.push_str(&format!(r#"<line x1="{x:.1}" y1="{y:.1}" x2="{:.1}" y2="{y:.1}" stroke="{c}" stroke-width="1.1"/>"#, x + rb.w));
                    (rb.draw)(x, base, out);
                }),
            }
        }
        Node::Delim { left, right, body } => {
            let rb = layout(body, size, color);
            let h = rb.ascent + rb.descent;
            let lw = if left.is_empty() { 0. } else { size * 0.55 };
            let rw = if right.is_empty() { 0. } else { size * 0.55 };
            let (l, r, c) = (left.clone(), right.clone(), color.to_owned());
            Rendered {
                w: lw + rb.w + rw,
                ascent: rb.ascent + 2.,
                descent: rb.descent + 2.,
                draw: Box::new(move |x, base, out| {
                    let fs = h.max(size);
                    if !l.is_empty() {
                        out.push_str(&format!(r#"<text x="{x:.1}" y="{:.1}" font-size="{fs:.1}" fill="{c}">{}</text>"#, base + rb.descent * 0.4, xml_escape(&l)));
                    }
                    (rb.draw)(x + lw, base, out);
                    if !r.is_empty() {
                        out.push_str(&format!(r#"<text x="{:.1}" y="{:.1}" font-size="{fs:.1}" fill="{c}">{}</text>"#, x + lw + rb.w, base + rb.descent * 0.4, xml_escape(&r)));
                    }
                }),
            }
        }
        Node::Matrix { left, right, rows } => {
            let cell_sz = size * 0.9;
            let rendered: Vec<Vec<Rendered>> = rows.iter().map(|r| r.iter().map(|c| layout(c, cell_sz, color)).collect()).collect();
            let cols = rendered.iter().map(Vec::len).max().unwrap_or(0);
            let mut col_w = vec![0f32; cols];
            let mut row_h = vec![0f32; rendered.len()];
            for (ri, r) in rendered.iter().enumerate() {
                for (ci, c) in r.iter().enumerate() {
                    col_w[ci] = col_w[ci].max(c.w);
                    row_h[ri] = row_h[ri].max(c.ascent + c.descent + 6.);
                }
            }
            let gap = 10.;
            let body_w = col_w.iter().sum::<f32>() + cols.saturating_sub(1) as f32 * gap;
            let total_h = row_h.iter().sum::<f32>().max(size);
            let lw = if left.is_empty() { 0. } else { size * 0.55 };
            let rw = if right.is_empty() { 0. } else { size * 0.55 };
            let (l, r, c) = (*left, *right, color.to_owned());
            Rendered {
                w: lw + body_w + rw + 4.,
                ascent: total_h / 2. + size * 0.25,
                descent: total_h / 2. - size * 0.25,
                draw: Box::new(move |x, base, out| {
                    let top = base - total_h / 2. - size * 0.25;
                    if !l.is_empty() {
                        out.push_str(&format!(r#"<text x="{x:.1}" y="{:.1}" font-size="{:.1}" fill="{c}">{}</text>"#, base + total_h * 0.28, total_h * 0.98, xml_escape(l)));
                    }
                    let mut ry = top;
                    for (ri, row) in rendered.iter().enumerate() {
                        let mut rx = x + lw + 2.;
                        let rh = row_h[ri];
                        for (ci, cell) in row.iter().enumerate() {
                            let cw = col_w[ci];
                            (cell.draw)(rx + (cw - cell.w) / 2., ry + rh / 2. + (cell.ascent - cell.descent) / 2., out);
                            rx += cw + gap;
                        }
                        ry += rh;
                    }
                    if !r.is_empty() {
                        out.push_str(&format!(r#"<text x="{:.1}" y="{:.1}" font-size="{:.1}" fill="{c}">{}</text>"#, x + lw + body_w + 4., base + total_h * 0.28, total_h * 0.98, xml_escape(r)));
                    }
                }),
            }
        }
    }
}

/// Renders a LaTeX math expression into a standalone SVG string.
pub fn render_math_svg(tex: &str, display: bool, color_hex: &str, font_px: f32) -> Result<String, String> {
    let trimmed = tex.trim();
    if trimmed.is_empty() {
        return Err("Empty math expression.".into());
    }
    let ast = Parser::new(trimmed).parse_seq(None);
    let size = if display { font_px * 1.18 } else { font_px };
    let rendered = layout(&ast, size, color_hex);
    let pad = if display { 12. } else { 3. };
    let w = (rendered.w + pad * 2.).max(16.);
    let h = (rendered.ascent + rendered.descent + pad * 2.).max(size);
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w:.1}" height="{h:.1}" viewBox="0 0 {w:.1} {h:.1}" font-family="Cambria Math, STIX Two Math, Times New Roman, Georgia, serif">"#
    );
    (rendered.draw)(pad, pad + rendered.ascent, &mut svg);
    svg.push_str("</svg>");
    Ok(svg)
}
