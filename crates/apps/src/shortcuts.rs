//! Unified registry of dock-owned global shortcuts and conflict reporting (shell roadmap row 0.4).
//!
//! Pure data and conflict detection live here so both `dock` (writer) and `settings` (viewer) share
//! a single list of bindings with zero Windows dependencies.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Runtime status of a shortcut binding.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShortcutState {
    /// Actively handled by the suite.
    Active,
    /// Turned off by the user's dock settings.
    DisabledBySetting,
    /// Active only when running in native `--shell` mode (without Explorer).
    ShellModeOnly,
    /// The suite app that handles this shortcut is not installed or disabled.
    ReplacedAppMissing,
    /// Primary hotkey was taken by another app; fell back to this alternative chord.
    Fallback(String),
    /// Conflicts with another binding or could not be registered.
    Conflict(String),
}

/// One shortcut registered by the suite.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutEntry {
    /// Stable identifier (e.g. `"launcher"`, `"snip"`).
    pub id: String,
    /// Human-readable key chord (e.g. `"Win+Shift+S"`).
    pub keys: String,
    /// PT-BR localization key describing what the shortcut does.
    pub action: String,
    /// Owning component (`"dock"`, `"capture"`, `"settings"`, `"tasks"`, `"suitefiles"`).
    pub owner: String,
    /// Current runtime state.
    pub state: ShortcutState,
}

/// Conflict between two or more bindings claiming the same normalized chord.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutConflict {
    pub keys: String,
    pub ids: Vec<String>,
}

/// Snapshot persisted by `dock` to `shortcuts-status.json` for `settings` to display.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutSnapshot {
    pub hook_active: bool,
    pub shell_mode: bool,
    pub launcher_hotkey: Option<String>,
    pub entries: Vec<ShortcutEntry>,
    pub conflicts: Vec<ShortcutConflict>,
}

/// Inputs from `dock` needed to build a complete [`ShortcutSnapshot`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RuntimeInputs {
    pub keys_on: bool,
    pub switcher_on: bool,
    pub snap_on: bool,
    pub shell_mode: bool,
    pub hook_active: bool,
    pub has_files: bool,
    pub has_capture: bool,
    pub has_settings: bool,
    pub has_tasks: bool,
    /// Which global launcher hotkey succeeded (`"alt-space"`, `"ctrl-alt-space"`, or `None`).
    pub launcher_hotkey: Option<&'static str>,
}

const STATUS_FILE: &str = "shortcuts-status";

/// Normalizes a human-readable key chord for duplicate/conflict detection.
pub fn normalize_keys(keys: &str) -> String {
    let mut parts: Vec<String> = keys
        .split('+')
        .map(|p| p.trim().to_ascii_lowercase())
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() > 1 {
        let last = parts.pop().unwrap();
        parts.sort();
        parts.push(last);
    }
    parts.join("+")
}

/// Finds every key chord claimed by two or more active/fallback bindings.
pub fn conflict_check(entries: &[ShortcutEntry]) -> Vec<ShortcutConflict> {
    let mut by_key: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for entry in entries {
        if matches!(entry.state, ShortcutState::DisabledBySetting | ShortcutState::ReplacedAppMissing) {
            continue;
        }
        let norm = normalize_keys(&entry.keys);
        if norm.is_empty() {
            continue;
        }
        by_key.entry(norm).or_default().push(entry.id.clone());
    }
    by_key
        .into_iter()
        .filter(|(_, ids)| ids.len() > 1)
        .map(|(keys, ids)| ShortcutConflict { keys, ids })
        .collect()
}

/// Builds the full canonical list of dock-owned shortcuts and computes any conflicts.
pub fn build_snapshot(r: RuntimeInputs) -> ShortcutSnapshot {
    let key_state = |cond: bool| -> ShortcutState {
        if !r.keys_on {
            ShortcutState::DisabledBySetting
        } else if !r.hook_active {
            ShortcutState::Conflict("hook-inactive".into())
        } else if !cond {
            ShortcutState::ReplacedAppMissing
        } else {
            ShortcutState::Active
        }
    };

    let shell_state = if !r.keys_on {
        ShortcutState::DisabledBySetting
    } else if !r.shell_mode {
        ShortcutState::ShellModeOnly
    } else if !r.hook_active {
        ShortcutState::Conflict("hook-inactive".into())
    } else {
        ShortcutState::Active
    };

    let launcher_entry = match r.launcher_hotkey {
        Some("alt-space") => ("Alt+Espaço".to_string(), ShortcutState::Active),
        Some(other) => (
            "Alt+Espaço".to_string(),
            ShortcutState::Fallback(other.replace('-', "+")),
        ),
        None => (
            "Alt+Espaço".to_string(),
            ShortcutState::Conflict("launcher-hotkey-busy".into()),
        ),
    };

    let mut entries = vec![
        ShortcutEntry {
            id: "launcher-hotkey".into(),
            keys: launcher_entry.0,
            action: m!("Buscar e iniciar apps").into(),
            owner: "dock".into(),
            state: launcher_entry.1,
        },
        ShortcutEntry {
            id: "start".into(),
            keys: "Win".into(),
            action: m!("Todos os apps e busca").into(),
            owner: "dock".into(),
            state: key_state(true),
        },
        ShortcutEntry {
            id: "search".into(),
            keys: "Win+S".into(),
            action: m!("Buscar apps, configurações, arquivos e na web").into(),
            owner: "dock".into(),
            state: key_state(true),
        },
        ShortcutEntry {
            id: "quick".into(),
            keys: "Win+A".into(),
            action: m!("Ajustes rápidos").into(),
            owner: "dock".into(),
            state: key_state(true),
        },
        ShortcutEntry {
            id: "notices".into(),
            keys: "Win+N".into(),
            action: m!("Notificações").into(),
            owner: "dock".into(),
            state: key_state(true),
        },
        ShortcutEntry {
            id: "clips".into(),
            keys: "Win+V".into(),
            action: m!("Área de transferência").into(),
            owner: "dock".into(),
            state: key_state(true),
        },
        ShortcutEntry {
            id: "emoji".into(),
            keys: "Win+.".into(),
            action: m!("Emojis e símbolos").into(),
            owner: "dock".into(),
            state: key_state(true),
        },
        ShortcutEntry {
            id: "files".into(),
            keys: "Win+E".into(),
            action: m!("Gerenciador de arquivos").into(),
            owner: "suitefiles".into(),
            state: key_state(r.has_files),
        },
        ShortcutEntry {
            id: "settings".into(),
            keys: "Win+I".into(),
            action: m!("Ajustes do PC").into(),
            owner: "settings".into(),
            state: key_state(r.has_settings),
        },
        ShortcutEntry {
            id: "run".into(),
            keys: "Win+R".into(),
            action: m!("Executar").into(),
            owner: "dock".into(),
            state: key_state(true),
        },
        ShortcutEntry {
            id: "system-menu".into(),
            keys: "Win+X".into(),
            action: m!("Menu de comandos").into(),
            owner: "dock".into(),
            state: key_state(true),
        },
        ShortcutEntry {
            id: "displays".into(),
            keys: "Win+P".into(),
            action: m!("Monitores").into(),
            owner: "dock".into(),
            state: key_state(true),
        },
        ShortcutEntry {
            id: "snip".into(),
            keys: "Win+Shift+S".into(),
            action: m!("Captura de tela").into(),
            owner: "capture".into(),
            state: key_state(r.has_capture),
        },
        ShortcutEntry {
            id: "print-screen".into(),
            keys: "PrintScreen".into(),
            action: m!("Captura de tela").into(),
            owner: "capture".into(),
            state: key_state(r.has_capture),
        },
        ShortcutEntry {
            id: "task-manager".into(),
            keys: "Ctrl+Shift+Esc".into(),
            action: m!("Gerenciador de Tarefas").into(),
            owner: "tasks".into(),
            state: key_state(r.has_tasks),
        },
        ShortcutEntry {
            id: "switcher".into(),
            keys: "Alt+Tab".into(),
            action: m!("Alternar janelas").into(),
            owner: "dock".into(),
            state: if !r.switcher_on {
                ShortcutState::DisabledBySetting
            } else if !r.hook_active {
                ShortcutState::Conflict("hook-inactive".into())
            } else {
                ShortcutState::Active
            },
        },
        ShortcutEntry {
            id: "overview".into(),
            keys: "Win+Tab".into(),
            action: m!("Visão geral").into(),
            owner: "dock".into(),
            state: if !r.keys_on || !r.switcher_on {
                ShortcutState::DisabledBySetting
            } else if !r.hook_active {
                ShortcutState::Conflict("hook-inactive".into())
            } else {
                ShortcutState::Active
            },
        },
        ShortcutEntry {
            id: "snap".into(),
            keys: "Win+Setas".into(),
            action: m!("Encaixar janelas").into(),
            owner: "dock".into(),
            state: key_state(r.snap_on),
        },
        ShortcutEntry {
            id: "app-digits".into(),
            keys: "Win+1..9".into(),
            action: m!("Alternar apps do dock").into(),
            owner: "dock".into(),
            state: key_state(true),
        },
        ShortcutEntry {
            id: "show-desktop".into(),
            keys: "Win+D".into(),
            action: m!("Mostrar área de trabalho").into(),
            owner: "dock".into(),
            state: shell_state.clone(),
        },
        ShortcutEntry {
            id: "next-layout".into(),
            keys: "Win+Espaço".into(),
            action: m!("Trocar idioma do teclado").into(),
            owner: "dock".into(),
            state: shell_state,
        },
    ];

    let conflicts = conflict_check(&entries);
    for c in &conflicts {
        for e in &mut entries {
            if c.ids.contains(&e.id) {
                e.state = ShortcutState::Conflict(c.ids.join(", "));
            }
        }
    }

    ShortcutSnapshot {
        hook_active: r.hook_active,
        shell_mode: r.shell_mode,
        launcher_hotkey: r.launcher_hotkey.map(str::to_owned),
        entries,
        conflicts,
    }
}

/// Localized label for a known shortcut id.
pub fn action_label(id: &str) -> &'static str {
    match id {
        "launcher-hotkey" => t!("Buscar e iniciar apps"),
        "start" => t!("Todos os apps e busca"),
        "search" => t!("Buscar apps, configurações, arquivos e na web"),
        "quick" => t!("Ajustes rápidos"),
        "notices" => t!("Notificações"),
        "clips" => t!("Área de transferência"),
        "emoji" => t!("Emojis e símbolos"),
        "files" => t!("Gerenciador de arquivos"),
        "settings" => t!("Ajustes do PC"),
        "run" => t!("Executar"),
        "system-menu" => t!("Menu de comandos"),
        "displays" => t!("Monitores"),
        "snip" | "print-screen" => t!("Captura de tela"),
        "task-manager" => t!("Gerenciador de Tarefas"),
        "switcher" => t!("Alternar janelas"),
        "overview" => t!("Visão geral"),
        "snap" => t!("Encaixar janelas"),
        "app-digits" => t!("Alternar apps do dock"),
        "show-desktop" => t!("Mostrar área de trabalho"),
        "next-layout" => t!("Trocar idioma do teclado"),
        _ => t!("Atalho"),
    }
}

/// Saves the runtime shortcut snapshot to `shortcuts-status.json`.
pub fn save_snapshot(snapshot: &ShortcutSnapshot) {
    suite::keep(STATUS_FILE, snapshot);
}

/// Loads the last saved shortcut snapshot, or builds a default preview if the dock has not written one yet.
pub fn load_snapshot() -> ShortcutSnapshot {
    let path = crate::data_dir().join(format!("{STATUS_FILE}.json"));
    if let Some(found) = kit::files::read_json::<ShortcutSnapshot>(&path) {
        if !found.entries.is_empty() {
            return found;
        }
    }
    let s = crate::Settings::load();
    build_snapshot(RuntimeInputs {
        keys_on: s.keys,
        switcher_on: s.switcher,
        snap_on: s.snap,
        shell_mode: false,
        hook_active: s.keys || s.switcher,
        has_files: true,
        has_capture: true,
        has_settings: true,
        has_tasks: true,
        launcher_hotkey: Some("alt-space"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_active_chords_are_reported_as_conflicts() {
        let entries = vec![
            ShortcutEntry {
                id: "a".into(),
                keys: "Shift+Win+S".into(),
                action: "A".into(),
                owner: "dock".into(),
                state: ShortcutState::Active,
            },
            ShortcutEntry {
                id: "b".into(),
                keys: "Win+Shift+S".into(),
                action: "B".into(),
                owner: "capture".into(),
                state: ShortcutState::Active,
            },
            ShortcutEntry {
                id: "c".into(),
                keys: "Win+Shift+S".into(),
                action: "C".into(),
                owner: "other".into(),
                state: ShortcutState::DisabledBySetting,
            },
        ];
        let conflicts = conflict_check(&entries);
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].ids, vec!["a", "b"]);
    }

    #[test]
    fn fallback_and_disabled_states_are_surfaced_cleanly() {
        let snap = build_snapshot(RuntimeInputs {
            keys_on: false,
            switcher_on: true,
            snap_on: true,
            shell_mode: false,
            hook_active: true,
            has_files: true,
            has_capture: false,
            has_settings: true,
            has_tasks: true,
            launcher_hotkey: Some("ctrl-alt-space"),
        });
        assert!(snap.conflicts.is_empty());
        let launcher = snap.entries.iter().find(|e| e.id == "launcher-hotkey").unwrap();
        assert_eq!(launcher.state, ShortcutState::Fallback("ctrl+alt+space".into()));
        let start = snap.entries.iter().find(|e| e.id == "start").unwrap();
        assert_eq!(start.state, ShortcutState::DisabledBySetting);
        let switcher = snap.entries.iter().find(|e| e.id == "switcher").unwrap();
        assert_eq!(switcher.state, ShortcutState::Active);
    }
}
