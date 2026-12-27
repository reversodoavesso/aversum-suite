//! `tf!` and `tn!`. Use them through the `lang` crate, which explains them.

use proc_macro::{Delimiter, Group, TokenStream, TokenTree};

/// The holes of a text as it is written in the code: what is before the colon and what is after it.
fn holes(text: &str) -> Result<Vec<(String, String)>, String> {
    let (mut found, mut at, chars) = (Vec::new(), 0, text.chars().collect::<Vec<_>>());
    while at < chars.len() {
        match (chars[at], chars.get(at + 1)) {
            // \u{301} is a letter.
            ('\\', Some('u')) => at = chars[at..].iter().position(|c| *c == '}').map_or(chars.len(), |n| at + n + 1),
            ('\\', _) | ('{', Some('{')) | ('}', Some('}')) => at += 2,
            ('{', _) => {
                let end = chars[at..].iter().position(|c| *c == '}').ok_or("a hole has no end")? + at;
                let hole: String = chars[at + 1..end].iter().collect();
                let (name, how) = hole.split_once(':').unwrap_or((&hole, ""));
                found.push((name.trim().to_owned(), how.to_owned()));
                at = end + 1;
            }
            _ => at += 1,
        }
    }
    Ok(found)
}

/// What is between the commas.
fn parts(tokens: TokenStream) -> Vec<Vec<TokenTree>> {
    let mut all = vec![Vec::new()];
    for t in tokens {
        match &t {
            TokenTree::Punct(p) if p.as_char() == ',' => all.push(Vec::new()),
            _ => all.last_mut().unwrap().push(t),
        }
    }
    if all.last().is_some_and(Vec::is_empty) {
        all.pop();
    }
    all
}

fn literal(part: &[TokenTree]) -> Result<String, String> {
    // A text that came through another macro is inside a group of its own.
    if let [TokenTree::Group(g)] = part && g.delimiter() == Delimiter::None {
        return literal(&g.stream().into_iter().collect::<Vec<_>>());
    }
    match part {
        [TokenTree::Literal(l)] if l.to_string().starts_with('"') => Ok(l.to_string()),
        _ => Err("a text in plain quotes goes here".into()),
    }
}

/// `&[("0", format!("{:02}", (hour))), ("name", format!("{name}"))]`
fn values(text: &str, args: &[Vec<TokenTree>]) -> Result<Vec<TokenTree>, String> {
    let (mut next, mut out) = (0, Vec::new());
    let code = |s: String| s.parse::<TokenStream>().map_err(|e| e.to_string());
    let named = |a: &Vec<TokenTree>| match &a[..] {
        [TokenTree::Ident(n), TokenTree::Punct(p), rest @ ..] if p.as_char() == '=' && !matches!(rest.first(), Some(TokenTree::Punct(q)) if q.as_char() == '=') => Some((n.to_string(), rest.to_vec())),
        _ => None,
    };
    let mut used = vec![false; args.len()];
    for (name, how) in holes(text)? {
        let how = if how.is_empty() { how } else { format!(":{how}") };
        let index = if name.is_empty() { next += 1; Some(next - 1) } else { name.parse::<usize>().ok() };
        let given = match index {
            Some(i) => {
                let a = args.get(i).ok_or_else(|| format!("there is no value for hole {i}"))?;
                used[i] = true;
                Some(a.clone())
            }
            None => args.iter().enumerate().find_map(|(i, a)| named(a).filter(|(n, _)| *n == name).map(|(_, v)| { used[i] = true; v })),
        };
        let key = index.map_or(name.clone(), |i| i.to_string());
        let mut format: Vec<TokenTree> = match &given {
            Some(_) => code(format!("\"{{{how}}}\","))?.into_iter().collect(),
            None => code(format!("\"{{{name}{how}}}\""))?.into_iter().collect(),
        };
        if let Some(value) = given {
            format.push(Group::new(Delimiter::None, value.into_iter().collect()).into());
        }
        let mut pair: Vec<TokenTree> = code(format!("\"{key}\", ::std::format!"))?.into_iter().collect();
        pair.push(Group::new(Delimiter::Parenthesis, format.into_iter().collect()).into());
        out.push(Group::new(Delimiter::Parenthesis, pair.into_iter().collect()).into());
        out.extend(code(",".into())?);
    }
    if let Some(i) = used.iter().position(|u| !u) {
        return Err(format!("value {i} has no hole"));
    }
    Ok(out)
}

fn call(name: &str, before: Vec<TokenTree>, values: Vec<TokenTree>) -> TokenStream {
    let mut all: Vec<TokenTree> = format!("::lang::{name}").parse::<TokenStream>().unwrap().into_iter().collect();
    let mut inside = before;
    inside.extend("&".parse::<TokenStream>().unwrap());
    inside.push(Group::new(Delimiter::Bracket, values.into_iter().collect()).into());
    all.push(Group::new(Delimiter::Parenthesis, inside.into_iter().collect()).into());
    all.into_iter().collect()
}

fn finish(done: Result<TokenStream, String>) -> TokenStream {
    done.unwrap_or_else(|why| format!("::std::compile_error!({why:?})").parse().unwrap())
}

#[proc_macro]
pub fn tf(input: TokenStream) -> TokenStream {
    finish((|| {
        let all = parts(input);
        let text = literal(all.first().ok_or("the text is missing")?)?;
        let values = values(&text, &all[1..])?;
        Ok(call("fill", format!("{text},").parse::<TokenStream>().unwrap().into_iter().collect(), values))
    })())
}

#[proc_macro]
pub fn tn(input: TokenStream) -> TokenStream {
    finish((|| {
        let all = parts(input);
        let [count, one, many, args @ ..] = &all[..] else { return Err("a number, the text for one and the text for more go here".into()) };
        let (one, many) = (literal(one)?, literal(many)?);
        let values = values(&many, args)?;
        let mut before = vec![Group::new(Delimiter::Parenthesis, count.iter().cloned().collect()).into()];
        before.extend(format!("as u64, {one}, {many},").parse::<TokenStream>().unwrap());
        Ok(call("count", before, values))
    })())
}
