//! Actions: what can be asked for, by whom, and why it was refused.

use serde_json::Value;

/// How much an action can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk {
    /// Changes nothing.
    Read,
    /// Can be put back.
    Change,
    /// Can be undone here but not outside: it listens or watches, sends something out, opens any file, or brings in or runs a
    /// program. The user does it with no question. For a program the user answers first. Holds the question, in the user's language.
    Reaches(&'static str),
    /// Cannot be put back. Holds what will be lost, in the user's language: the question is asked with these words.
    Destructive(&'static str),
}

/// Who asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caller {
    /// A person, at the window.
    User,
    Program,
}

/// One action, as programs see it. Its name is the action's, in kebab case.
#[derive(Clone, Copy, Debug)]
pub struct Command {
    pub name: &'static str,
    /// For agents, in English.
    pub about: &'static str,
    pub risk: Risk,
    /// It gives what the user wrote or keeps, which has a switch of its own.
    pub private: bool,
    /// Asked every time: the user cannot allow it for as long as the app is open.
    pub each: bool,
    /// Its arguments, as JSON. A test holds it to the action it stands for.
    pub example: &'static str,
    /// Optional keyboard shortcut metadata (e.g. `"Ctrl+S"`), surfaced in JSON schemas.
    pub shortcut: &'static str,
}

impl Command {
    const fn new(name: &'static str, about: &'static str, risk: Risk) -> Self {
        Self { name, about, risk, private: false, each: matches!(risk, Risk::Destructive(_)), example: "", shortcut: "" }
    }

    pub const fn read(name: &'static str, about: &'static str) -> Self {
        Self::new(name, about, Risk::Read)
    }

    pub const fn change(name: &'static str, about: &'static str) -> Self {
        Self::new(name, about, Risk::Change)
    }

    /// `asks` is the question a program's request puts to the user.
    pub const fn reaches(name: &'static str, about: &'static str, asks: &'static str) -> Self {
        Self::new(name, about, Risk::Reaches(asks))
    }

    pub const fn destructive(name: &'static str, about: &'static str, lost: &'static str) -> Self {
        Self::new(name, about, Risk::Destructive(lost))
    }

    pub const fn private(mut self) -> Self {
        self.private = true;
        self
    }

    /// For what listens, watches, or brings in and runs programs.
    pub const fn each_time(mut self) -> Self {
        self.each = true;
        self
    }

    pub const fn with(mut self, example: &'static str) -> Self {
        self.example = example;
        self
    }

    /// Declares the keyboard shortcut associated with this command for documentation and schemas.
    pub const fn shortcut(mut self, keys: &'static str) -> Self {
        self.shortcut = keys;
        self
    }

    /// MCP tool annotations derived from this command's risk level.
    pub fn mcp_annotations(&self) -> Value {
        match self.risk {
            Risk::Read => serde_json::json!({
                "readOnlyHint": true,
                "destructiveHint": false,
                "openWorldHint": false
            }),
            Risk::Change => serde_json::json!({
                "readOnlyHint": false,
                "destructiveHint": false,
                "openWorldHint": false
            }),
            Risk::Reaches(_) => serde_json::json!({
                "readOnlyHint": false,
                "destructiveHint": false,
                "openWorldHint": true
            }),
            Risk::Destructive(_) => serde_json::json!({
                "readOnlyHint": false,
                "destructiveHint": true,
                "openWorldHint": false
            }),
        }
    }

    /// Emits a machine-readable JSON Schema description of this command and its parameters.
    pub fn schema(&self) -> Value {
        let risk = match self.risk {
            Risk::Read => "read",
            Risk::Change => "change",
            Risk::Reaches(_) => "reaches",
            Risk::Destructive(_) => "destructive",
        };
        let parameters = infer_schema(self.example);
        serde_json::json!({
            "name": self.name,
            "description": self.about,
            "risk": risk,
            "private": self.private,
            "each_time": self.each,
            "shortcut": (!self.shortcut.is_empty()).then_some(self.shortcut),
            "annotations": self.mcp_annotations(),
            "parameters": parameters,
        })
    }

    /// Whether it may run without asking the user on screen.
    pub fn allows(&self, caller: Caller) -> bool {
        caller == Caller::User || matches!(self.risk, Risk::Read | Risk::Change)
    }

    /// `notes.read read, private`, as `commands.txt` of the apps holds it.
    pub fn line(&self, part: &str) -> String {
        let risk = match self.risk {
            Risk::Read => "read",
            Risk::Change => "change",
            Risk::Reaches(_) => "reaches",
            Risk::Destructive(_) => "destructive",
        };
        format!("{part}.{} {risk}{}", self.name, if self.private { ", private" } else { "" })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Part of the scaffold: the interface is there and the work is not.
    NotBuilt,
    /// Only the user can answer, at the window.
    NeedsUser,
    Unknown(String),
    /// The arguments do not fit.
    Wrong(String),
    Failed(String),
}

impl Refusal {
    /// For the user.
    pub fn text(&self) -> String {
        match self {
            Self::NotBuilt => t!("Ainda não foi construído.").into(),
            Self::NeedsUser => t!("Só pode ser confirmado na janela.").into(),
            Self::Unknown(name) => tf!("Não existe a ação {name}."),
            Self::Wrong(why) => tf!("Pedido inválido: {why}"),
            Self::Failed(why) => why.clone(),
        }
    }
}

pub type Outcome = Result<Value, Refusal>;

/// The answer of an action that is still to be built.
pub fn later() -> Outcome {
    Err(Refusal::NotBuilt)
}

/// `{"do": name, "with": arguments}`, the form every action has as data.
pub(crate) fn packed(name: &str, with: Value) -> Value {
    if with.is_null() { serde_json::json!({ "do": name }) } else { serde_json::json!({ "do": name, "with": with }) }
}

/// Infers a JSON Schema fragment from a command's example JSON literal.
pub fn infer_schema(example: &str) -> Value {
    fn type_of(v: &Value) -> Value {
        match v {
            Value::Null => serde_json::json!({ "type": "null" }),
            Value::Bool(_) => serde_json::json!({ "type": "boolean" }),
            Value::Number(n) if n.is_i64() || n.is_u64() => serde_json::json!({ "type": "integer" }),
            Value::Number(_) => serde_json::json!({ "type": "number" }),
            Value::String(_) => serde_json::json!({ "type": "string" }),
            Value::Array(items) => {
                let item = items.first().map(type_of).unwrap_or_else(|| serde_json::json!({}));
                serde_json::json!({ "type": "array", "items": item })
            }
            Value::Object(map) => {
                let props: serde_json::Map<String, Value> = map.iter().map(|(k, val)| (k.clone(), type_of(val))).collect();
                let required: Vec<Value> = map.keys().cloned().map(Value::String).collect();
                serde_json::json!({
                    "type": "object",
                    "properties": props,
                    "required": required,
                    "additionalProperties": false
                })
            }
        }
    }
    let trimmed = example.trim();
    if trimmed.is_empty() {
        return serde_json::json!({ "type": "null" });
    }
    match serde_json::from_str::<Value>(trimmed) {
        Ok(v) => type_of(&v),
        Err(_) => serde_json::json!({ "type": "string" }),
    }
}

/// Parsed `--do <command> [json-args]` CLI request.
#[derive(Clone, Debug, PartialEq)]
pub struct CliCall {
    pub name: String,
    pub with: Value,
}

/// Parses `--do <command> [json-args]` from process arguments.
pub fn parse_cli_do(args: &[std::ffi::OsString]) -> Result<Option<CliCall>, Refusal> {
    let Some(pos) = args.iter().position(|a| a == "--do") else { return Ok(None) };
    let name = args
        .get(pos + 1)
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| Refusal::Wrong("expected command name after --do".into()))?
        .to_owned();
    let with = match args.get(pos + 2).and_then(|s| s.to_str()) {
        None => Value::Null,
        Some(raw) if raw.starts_with("--") => Value::Null,
        Some(raw) => serde_json::from_str(raw).map_err(|e| Refusal::Wrong(format!("invalid JSON args: {e}")))?,
    };
    Ok(Some(CliCall { name, with }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_never_runs_what_cannot_be_put_back() {
        let erase = Command::destructive("erase", "Erases", "Tudo");
        assert!(erase.allows(Caller::User) && !erase.allows(Caller::Program));
        assert!(Command::change("rename", "Renames").allows(Caller::Program));
        let film = Command::reaches("film", "Films", "Ligar a câmera?");
        assert!(film.allows(Caller::User) && !film.allows(Caller::Program));
        assert_eq!(Command::read("read", "Reads").private().line("notes"), "notes.read read, private");
    }

    #[test]
    fn no_arguments_means_no_field_for_them() {
        assert_eq!(packed("clear", Value::Null).to_string(), r#"{"do":"clear"}"#);
        assert_eq!(packed("show", 2.into())["with"], 2);
    }

    #[test]
    fn command_schema_and_shortcut_emit_machine_readable_metadata() {
        let cmd = Command::change("open-note", "Opens a note")
            .shortcut("Ctrl+O")
            .with(r#"{"id":1,"pin":true}"#);
        let schema = cmd.schema();
        assert_eq!(schema["name"], "open-note");
        assert_eq!(schema["risk"], "change");
        assert_eq!(schema["shortcut"], "Ctrl+O");
        assert_eq!(schema["parameters"]["type"], "object");
        assert_eq!(schema["parameters"]["properties"]["id"]["type"], "integer");
        assert_eq!(schema["parameters"]["properties"]["pin"]["type"], "boolean");
    }

    #[test]
    fn parse_cli_do_handles_args_and_rejects_bad_json() {
        let os = |s: &str| std::ffi::OsString::from(s);
        assert_eq!(parse_cli_do(&[os("foo")]).unwrap(), None);
        assert_eq!(
            parse_cli_do(&[os("--do"), os("list")]).unwrap(),
            Some(CliCall { name: "list".into(), with: Value::Null })
        );
        assert_eq!(
            parse_cli_do(&[os("--do"), os("add"), os(r#"{"text":"hi"}"#)]).unwrap(),
            Some(CliCall { name: "add".into(), with: serde_json::json!({"text": "hi"}) })
        );
        assert!(parse_cli_do(&[os("--do")]).is_err());
        assert!(parse_cli_do(&[os("--do"), os("add"), os("{bad")]).is_err());
    }
}
