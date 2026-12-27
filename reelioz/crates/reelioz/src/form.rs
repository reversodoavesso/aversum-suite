//! Formulários descritos por dados. O mesmo código desenha as telas de ajustes, os diálogos
//! e os formulários de cada indexer ou cliente, a partir do esquema que o servidor informa.

use axum::http::Method;
use reelix_api_types::providers::{FieldKind, FieldSchema};
use serde_json::{Map, Value, json};

use crate::model::Page;

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub value: Value,
    pub label: String,
}

pub fn choice(value: impl Into<Value>, label: impl Into<String>) -> Choice {
    Choice { value: value.into(), label: label.into() }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Text,
    Secret,
    Number,
    Bool,
    Folder,
    File,
    /// Textos separados por vírgula.
    List,
    /// Números inteiros separados por vírgula.
    Numbers,
    /// JSON colado pelo usuário.
    Json,
    Select(Vec<Choice>),
    Multi(Vec<Choice>),
    /// Opções que são bits de um mesmo número, como as permissões.
    Flags(Vec<Choice>),
}

/// Os bits de uma opção de `Kind::Flags`.
fn bits(c: &Choice) -> u64 {
    c.value.as_u64().unwrap_or(0)
}

#[derive(Clone, Debug)]
pub struct Field {
    /// Caminho no corpo do pedido: `settings.host`, `items.3.allowed`. Vazio é o corpo inteiro.
    pub key: String,
    pub label: String,
    pub help: String,
    pub kind: Kind,
    pub value: Value,
    pub required: bool,
    /// Vazio vira `null` em vez de texto vazio.
    pub nullable: bool,
    pub advanced: bool,
}

pub fn field(key: &str, label: &str, kind: Kind) -> Field {
    Field {
        key: key.into(),
        label: label.into(),
        help: String::new(),
        kind,
        value: Value::Null,
        required: false,
        nullable: false,
        advanced: false,
    }
}

impl Field {
    pub fn value(mut self, v: impl Into<Value>) -> Self {
        self.value = v.into();
        self
    }

    pub fn help(mut self, h: impl Into<String>) -> Self {
        self.help = h.into();
        self
    }

    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    pub fn nullable(mut self) -> Self {
        self.nullable = true;
        self
    }

    pub fn advanced(mut self) -> Self {
        self.advanced = true;
        self
    }

    /// Um campo do esquema de um provedor, com o valor salvo ou o padrão dele.
    pub fn from_schema(f: &FieldSchema, saved: Option<&Value>) -> Self {
        let choices = |options: &[reelix_api_types::providers::SelectOption]| {
            options.iter().map(|o| choice(o.value.clone(), o.label.clone())).collect()
        };
        let kind = match &f.kind {
            FieldKind::Text | FieldKind::Url => Kind::Text,
            FieldKind::Secret => Kind::Secret,
            FieldKind::Number => Kind::Number,
            FieldKind::Bool => Kind::Bool,
            FieldKind::Path => Kind::Folder,
            FieldKind::List => Kind::List,
            FieldKind::Select { options } => Kind::Select(choices(options)),
            FieldKind::MultiSelect { options } => Kind::Multi(choices(options)),
        };
        let help = f.help.clone().or_else(|| f.placeholder.as_ref().map(|p| format!("Exemplo: {p}")));
        Self {
            key: format!("settings.{}", f.name),
            label: f.label.clone(),
            help: help.unwrap_or_default(),
            kind,
            value: saved.or(f.default.as_ref()).cloned().unwrap_or(Value::Null),
            required: f.required && f.default.is_none(),
            nullable: true,
            advanced: f.advanced,
        }
    }

    /// O texto inicial de um campo digitável.
    pub fn text(&self) -> String {
        match &self.value {
            Value::Null => String::new(),
            Value::String(s) => s.clone(),
            Value::Array(items) => items
                .iter()
                .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
                .collect::<Vec<_>>()
                .join(", "),
            v => v.to_string(),
        }
    }

    /// O estado inicial do controle.
    pub fn answer(&self) -> Answer {
        match &self.kind {
            Kind::Bool => Answer::On(self.value.as_bool().unwrap_or(false)),
            Kind::Select(options) => Answer::One(options.iter().position(|o| o.value == self.value)),
            Kind::Multi(options) => {
                let set = self.value.as_array().cloned().unwrap_or_default();
                Answer::Many(options.iter().map(|o| set.contains(&o.value)).collect())
            }
            Kind::Flags(options) => {
                let set = self.value.as_u64().unwrap_or(0);
                Answer::Many(options.iter().map(|o| bits(o) != 0 && set & bits(o) == bits(o)).collect())
            }
            _ => Answer::Text(self.text()),
        }
    }

    fn read(&self, answer: &Answer) -> Result<Value, String> {
        let missing = || Err(format!("Preencha \"{}\".", self.label));
        match (&self.kind, answer) {
            (_, Answer::On(on)) => Ok(Value::Bool(*on)),
            (Kind::Select(options), Answer::One(at)) => match at.and_then(|i| options.get(i)) {
                Some(o) => Ok(o.value.clone()),
                None if self.required => missing(),
                // Um valor salvo que não está na lista continua como estava.
                None => Ok(self.value.clone()),
            },
            (Kind::Multi(_), Answer::Many(on)) if self.required && !on.contains(&true) => missing(),
            (Kind::Flags(options), Answer::Many(on)) => {
                // Um bit que a tela não conhece continua como estava.
                let known = options.iter().fold(0, |all, o| all | bits(o));
                let kept = self.value.as_u64().unwrap_or(0) & !known;
                Ok(json!(options.iter().zip(on).filter(|(_, on)| **on).fold(kept, |all, (o, _)| all | bits(o))))
            }
            (Kind::Multi(options), Answer::Many(on)) => {
                Ok(options.iter().zip(on).filter(|(_, on)| **on).map(|(o, _)| o.value.clone()).collect())
            }
            (kind, Answer::Text(text)) => {
                // Senhas ficam exatamente como digitadas.
                let text = if *kind == Kind::Secret { text.as_str() } else { text.trim() };
                if text.is_empty() {
                    return match kind {
                        _ if self.required => missing(),
                        Kind::List | Kind::Numbers if !self.nullable => Ok(json!([])),
                        Kind::Text | Kind::Secret | Kind::Folder | Kind::File if !self.nullable => Ok(json!("")),
                        Kind::Number if !self.nullable => missing(),
                        _ => Ok(Value::Null),
                    };
                }
                match kind {
                    Kind::Number => number(text).ok_or_else(|| format!("\"{}\" precisa ser um número.", self.label)),
                    Kind::List => Ok(self.list(text)),
                    Kind::Numbers => {
                        let list = text.split([',', ' ']).filter(|t| !t.is_empty()).map(str::parse::<u32>).collect::<Result<Vec<_>, _>>();
                        list.map(|l| json!(l)).map_err(|_| format!("\"{}\" aceita só números, separados por vírgula.", self.label))
                    }
                    Kind::Json => serde_json::from_str(text).map_err(|e| format!("JSON inválido: {e}")),
                    _ => Ok(json!(text)),
                }
            }
            _ => Err(format!("Valor inválido em \"{}\".", self.label)),
        }
    }

    /// Mantém números como números quando a lista salva ou padrão é numérica (categorias).
    fn list(&self, text: &str) -> Value {
        let numeric = self.value.as_array().is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_number));
        text.split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| if numeric { number(t).unwrap_or_else(|| json!(t)) } else { json!(t) })
            .collect()
    }
}

fn number(text: &str) -> Option<Value> {
    if let Ok(i) = text.parse::<i64>() {
        return Some(json!(i));
    }
    let f = text.replace(',', ".").parse::<f64>().ok()?;
    f.is_finite().then(|| json!(f))
}

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Text(String),
    On(bool),
    One(Option<usize>),
    Many(Vec<bool>),
}

#[derive(Clone, Debug)]
pub struct Form {
    pub title: String,
    pub intro: String,
    pub fields: Vec<Field>,
    pub method: Method,
    pub path: String,
    /// Campos que não aparecem no formulário e voltam ao servidor como vieram.
    pub base: Value,
    pub submit: String,
    pub done: String,
    pub danger: bool,
    /// Manda os campos na query string (exclusões).
    pub in_query: bool,
    /// Rota que testa os valores sem salvar.
    pub test: Option<String>,
    pub then: Option<Page>,
}

impl Form {
    pub fn new(title: impl Into<String>, method: Method, path: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            intro: String::new(),
            fields: Vec::new(),
            method,
            path: path.into(),
            base: Value::Object(Map::new()),
            submit: "Salvar".into(),
            done: "Alterações salvas.".into(),
            danger: false,
            in_query: false,
            test: None,
            then: None,
        }
    }

    pub fn intro(mut self, text: impl Into<String>) -> Self {
        self.intro = text.into();
        self
    }

    pub fn fields(mut self, fields: impl IntoIterator<Item = Field>) -> Self {
        self.fields.extend(fields);
        self
    }

    /// Usa `base` como corpo e preenche com ele os campos ainda sem valor.
    pub fn base(mut self, base: Value) -> Self {
        for f in &mut self.fields {
            if f.value.is_null()
                && let Some(v) = lookup(&base, &f.key)
            {
                f.value = v.clone();
            }
        }
        self.base = base;
        self
    }

    pub fn submit(mut self, label: &str, done: &str) -> Self {
        self.submit = label.into();
        self.done = done.into();
        self
    }

    pub fn then(mut self, page: Page) -> Self {
        self.then = Some(page);
        self
    }

    pub fn test(mut self, path: impl Into<String>) -> Self {
        self.test = Some(path.into());
        self
    }

    /// Exclusão com a opção de apagar os arquivos do disco.
    pub fn delete(what: &str, path: String, then: Page) -> Self {
        let mut form = Self::new(format!("Excluir {what}?"), Method::DELETE, path)
            .intro("O item sai da biblioteca. Os arquivos só são apagados se você marcar a opção abaixo.")
            .fields([field("delete_files", "Apagar também os arquivos do disco", Kind::Bool)])
            .submit("Excluir", "Item excluído.")
            .then(then);
        form.danger = true;
        form.in_query = true;
        form
    }

    pub fn body(&self, answers: &[Answer]) -> Result<Value, String> {
        let mut body = self.base.clone();
        for (f, answer) in self.fields.iter().zip(answers) {
            store(&mut body, &f.key, f.read(answer)?);
        }
        Ok(body)
    }

    /// Caminho e corpo finais do pedido.
    pub fn request(&self, answers: &[Answer]) -> Result<(String, Option<Value>), String> {
        let body = self.body(answers)?;
        if !self.in_query {
            return Ok((self.path.clone(), Some(body)));
        }
        let query = body
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| format!("{k}={}", crate::api::encode(&v.as_str().map_or_else(|| v.to_string(), str::to_owned))))
            .collect::<Vec<_>>()
            .join("&");
        Ok((format!("{}?{query}", self.path), None))
    }
}

pub fn lookup<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').filter(|p| !p.is_empty()).try_fold(value, |v, part| match v {
        Value::Array(items) => items.get(part.parse::<usize>().ok()?),
        _ => v.get(part),
    })
}

fn store(target: &mut Value, path: &str, value: Value) {
    if path.is_empty() {
        *target = value;
        return;
    }
    let (head, rest) = path.split_once('.').unwrap_or((path, ""));
    if let Value::Array(items) = target {
        if let Some(item) = head.parse::<usize>().ok().and_then(|i| items.get_mut(i)) {
            store(item, rest, value);
        }
        return;
    }
    if !target.is_object() {
        *target = Value::Object(Map::new());
    }
    store(&mut target[head], rest, value);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answers(form: &Form) -> Vec<Answer> {
        form.fields.iter().map(Field::answer).collect()
    }

    #[test]
    fn saving_untouched_settings_changes_nothing() {
        let base = json!({"a": "x", "n": 3, "on": true, "tags": [1, 2], "keep": {"b": null}, "list": [2000, 2010]});
        let form = Form::new("t", Method::PUT, "/x")
            .fields([
                field("a", "A", Kind::Text),
                field("n", "N", Kind::Number),
                field("on", "On", Kind::Bool),
                field("keep.b", "B", Kind::Text).nullable(),
                field("list", "L", Kind::List),
            ])
            .base(base.clone());
        assert_eq!(form.body(&answers(&form)).unwrap(), base);
    }

    #[test]
    fn nested_and_indexed_paths_are_written() {
        let form = Form::new("t", Method::PUT, "/x")
            .fields([field("items.1.allowed", "HD", Kind::Bool)])
            .base(json!({"items": [{"allowed": true}, {"allowed": false}]}));
        let body = form.body(&[Answer::On(true)]).unwrap();
        assert_eq!(body, json!({"items": [{"allowed": true}, {"allowed": true}]}));
    }

    #[test]
    fn required_and_numeric_fields_are_checked() {
        let form = Form::new("t", Method::POST, "/x").fields([
            field("host", "Host", Kind::Text).required(),
            field("port", "Porta", Kind::Number),
        ]);
        let text = |s: &str| Answer::Text(s.into());
        assert!(form.body(&[text(" "), text("1")]).unwrap_err().contains("Host"));
        assert!(form.body(&[text("h"), text("abc")]).unwrap_err().contains("número"));
        assert_eq!(form.body(&[text("h"), text("8080")]).unwrap(), json!({"host": "h", "port": 8080}));
    }

    #[test]
    fn passwords_keep_their_spaces() {
        let f = field("p", "Senha", Kind::Secret);
        assert_eq!(f.read(&Answer::Text(" a b ".into())).unwrap(), json!(" a b "));
    }

    #[test]
    fn a_saved_choice_that_left_the_list_is_kept() {
        let f = field("c", "C", Kind::Select(vec![choice(1, "um")])).value(9);
        assert_eq!(f.read(&f.answer()).unwrap(), json!(9));
    }

    #[test]
    fn flags_are_one_number_and_unknown_bits_stay() {
        let f = field("p", "P", Kind::Flags(vec![choice(1, "um"), choice(4, "quatro")])).value(5 | 64);
        assert_eq!(f.answer(), Answer::Many(vec![true, true]));
        assert_eq!(f.read(&f.answer()).unwrap(), json!(5 | 64));
        assert_eq!(f.read(&Answer::Many(vec![false, true])).unwrap(), json!(4 | 64));
    }

    #[test]
    fn number_lists_are_numbers() {
        let f = field("s", "Temporadas", Kind::Numbers).nullable();
        assert_eq!(f.read(&Answer::Text("1, 2,3".into())).unwrap(), json!([1, 2, 3]));
        assert_eq!(f.read(&Answer::Text(String::new())).unwrap(), Value::Null);
        assert!(f.read(&Answer::Text("1, dois".into())).is_err());
    }

    #[test]
    fn a_required_choice_of_many_needs_one() {
        let f = field("e", "Episódios", Kind::Multi(vec![choice(1, "um")])).required();
        assert!(f.read(&Answer::Many(vec![false])).is_err());
        assert_eq!(f.read(&Answer::Many(vec![true])).unwrap(), json!([1]));
    }

    #[test]
    fn deletes_go_in_the_query() {
        let form = Form::delete("o filme", "/movies/3".into(), Page::Movies);
        assert_eq!(form.request(&[Answer::On(true)]).unwrap(), ("/movies/3?delete_files=true".into(), None));
    }
}
