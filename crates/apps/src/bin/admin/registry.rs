//! The registry: its keys on the left, the values of the open one on the right. Only values of the user's own part are written.

use super::*;
use kit::{InputEvent, ScrollArea, text_input};
use rf_win::admin::registry::{self, ROOTS, Read};
use std::time::Duration;

/// Results of a search, and how long it looks.
const MOST: usize = 200;
const PATIENCE: Duration = Duration::from_secs(20);

pub struct Registry {
    /// Empty: the roots.
    key: String,
    read: Feed<Read>,
    path: Entity<InputState>,
    text: Entity<InputState>,
    value: Entity<InputState>,
    /// Keys that hold what was looked for, and whether all were looked at.
    found: Option<Feed<(Vec<String>, bool)>>,
    undo: Option<registry::Kept>,
}

fn journal() -> PathBuf {
    apps::data_dir().join("registry-undo.txt")
}

fn parent(key: &str) -> String {
    key.rsplit_once('\\').map(|k| k.0.to_owned()).unwrap_or_default()
}

/// What `rf-win` calls the types of values: marked here, so that they are translated.
const _: [&str; 6] = [m!("Texto"), m!("Texto com variáveis"), m!("Lista"), m!("Número"), m!("Número longo"), m!("Dados")];

impl Registry {
    /// The last value written, which can be put back.
    pub(super) fn last(&self) -> Option<&registry::Kept> {
        self.undo.as_ref()
    }

    pub(super) fn search(&self) -> Entity<InputState> {
        self.text.clone()
    }

    /// Of the value in this row.
    pub(super) fn name_of(&self, row: usize) -> Option<String> {
        Some(self.read.get()?.values.get(row)?.name.clone())
    }

    pub(super) fn new(window: &mut Window, cx: &mut Context<Admin>) -> Self {
        Self {
            key: ROOTS[0].into(), read: Feed::Loading, path: text_field(t!("Chave"), window, cx), text: text_field(t!("Buscar daqui para baixo"), window, cx),
            value: text_field(t!("Valor"), window, cx), found: None, undo: None,
        }
    }

    /// Enter in the path opens it; in the search, looks.
    pub(super) fn follow(&self, window: &mut Window, cx: &mut Context<Admin>) -> gpui::Subscription {
        let look = cx.subscribe_in(&self.text, window, |this, text, e: &InputEvent, window, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                let text = text.read(cx).value().to_string();
                this.send(Act::FindInKey { text }, window, cx);
            }
        });
        let open = cx.subscribe_in(&self.path, window, |this, path, e: &InputEvent, window, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                let key = path.read(cx).value().to_string();
                this.send(Act::OpenKey { key }, window, cx);
            }
        });
        gpui::Subscription::join(look, open)
    }
}

impl Admin {
    pub(super) fn read_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.registry.key.clone();
        self.job_in(window, cx, move || {
            let read = if key.is_empty() { Ok(Read { keys: ROOTS.map(String::from).to_vec(), values: Vec::new() }) } else { registry::read(&key) };
            (key, read, registry::last(&journal()))
        }, |this, (key, read, undo), window, cx| {
            this.registry.undo = undo;
            if this.registry.key == key {
                let before = this.chosen_value().cloned();
                this.registry.read = match read {
                    Ok(read) => Feed::Ready(read),
                    Err(_) => Feed::Failed(t!("A chave não existe, ou só um administrador pode ler.").into()),
                };
                // Undone or changed outside: the field shows what is there now. What is being typed over the same value stays.
                if this.chosen_value() != before.as_ref() {
                    this.registry_chosen(window, cx);
                }
            }
        });
    }

    fn open_key(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) {
        self.registry.key = key;
        self.registry_shown(window, cx);
        self.registry.read = Feed::Loading;
        self.registry.found = None;
        self.selected = None;
        self.read_key(window, cx);
    }

    /// The open key in the field above.
    pub(super) fn registry_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.registry.key.clone();
        self.registry.path.update(cx, |p, cx| p.set_value(key, window, cx));
    }

    /// The value goes to the field below, to be changed.
    pub(super) fn registry_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.chosen_value().map(|v| v.text.clone()).unwrap_or_default();
        if self.registry.value.read(cx).value() != text.as_str() {
            self.registry.value.update(cx, |f, cx| f.set_value(text, window, cx));
        }
    }

    fn chosen_value(&self) -> Option<&registry::Value> {
        let name = self.selected.as_ref()?;
        self.registry.read.get()?.values.iter().find(|v| v.name == *name)
    }

    pub(super) fn registry_act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::OpenKey { key } if key.trim().is_empty() => self.open_key(String::new(), window, cx),
            Act::OpenKey { key } => {
                let Some((root, rest)) = registry::parse(&key) else { return Err(Refusal::Failed(t!("Comece por HKCU, HKLM, HKCR ou HKU.").into())) };
                self.open_key(if rest.is_empty() { root.to_owned() } else { format!(r"{root}\{rest}") }, window, cx);
            }
            // Read here: a program asked and waits for the answer, and one key is quick.
            Act::ReadKey { key } => {
                return registry::read(&key).map_err(|e| Refusal::Failed(e.into()))
                    .map(|r| serde_json::json!({ "keys": r.keys, "values": r.values.iter().map(|v| serde_json::json!({ "name": v.name, "kind": v.kind, "text": v.text })).collect::<Vec<_>>() }));
            }
            Act::FindInKey { text } => {
                if text.trim().is_empty() || self.registry.key.is_empty() {
                    return done();
                }
                let key = self.registry.key.clone();
                self.registry.found = Some(Feed::Loading);
                job(cx, move || registry::find(&key, &text, MOST, PATIENCE), |this, found, _| {
                    // (gone, when a key was opened in the meantime)
                    if this.registry.found.is_some() {
                        this.registry.found = Some(Feed::Ready(found));
                    }
                });
            }
            Act::WriteValue { key, name, value } => self.job_in(window, cx, move || registry::write(&key, &name, &value, &journal()), |this, wrote, window, cx| {
                if let Err(e) = wrote {
                    eprintln!("not written: {e}");
                    cx.emit(Note::Refused(Refusal::Failed(t!("O valor não foi gravado. Um número só aceita algarismos.").into())));
                }
                this.read_key(window, cx);
            }),
            Act::UndoValue => {
                let Some(last) = self.registry.undo.clone() else { return failed(t!("O valor anterior não voltou.")) };
                self.job_in(window, cx, move || registry::undo(&journal(), &last), |this, back, window, cx| {
                    if let Err(e) = back {
                        eprintln!("not undone: {e}");
                        cx.emit(Note::Refused(Refusal::Failed(t!("O valor anterior não voltou.").into())));
                    }
                    this.read_key(window, cx);
                });
            }
            _ => {}
        }
        done()
    }

    pub(super) fn registry_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let this = &self.registry;
        let up = Act::OpenKey { key: parent(&this.key) };
        let look = Act::FindInKey { text: this.text.read(cx).value().to_string() };
        let top = h_flex().flex_shrink_0().gap(space::SM)
            .child(kit::IconButton::new("up", IconName::ArrowUp, t!("Um nível acima")).disabled(this.key.is_empty()).on_click(press(cx, up)))
            .child(div().flex_1().min_w_0().child(text_input(&this.path, cx)))
            .child(div().w(px(230.)).flex_shrink_0().child(search_field(&this.text, t!("Limpar"), cx)))
            .child(Button::new("find-in-key", t!("Buscar")).disabled(this.key.is_empty()).on_click(press(cx, look)));

        if let Some(found) = &this.found {
            let list = match found {
                Feed::Loading => h_flex().size_full().justify_center().gap(space::SM).child(kit::Spinner::new(t!("Buscando"))).child(muted(t!("Buscando por até 20 segundos"), cx)).into_any_element(),
                found => found.show(IconName::Search, cx, |(keys, all)| {
                    if keys.is_empty() {
                        return kit::empty_state(IconName::Search, t!("Nada encontrado"), if *all { t!("Tente outra palavra, ou comece mais acima.") } else { t!("O tempo acabou antes do fim. Comece mais abaixo.") }, cx).into_any_element();
                    }
                    let rows = keys.iter().enumerate().map(|(i, k)| ListRow::new(("found", i), k.clone()).icon(IconName::Folder).on_click(press(cx, Act::OpenKey { key: k.clone() })));
                    let count = if *all { tn!(keys.len(), "1 chave", "{} chaves", keys.len()) } else { tn!(keys.len(), "1 chave, e pode haver mais", "{} chaves, e pode haver mais", keys.len()) };
                    ScrollArea::new("found", v_flex().child(section_label(count, cx)).children(rows)).into_any_element()
                }),
            };
            let back = Button::new("close-found", t!("Fechar a busca")).on_click(press(cx, Act::OpenKey { key: this.key.clone() }));
            return vec![top.into_any_element(), v_flex().flex_1().min_h_0().child(list).into_any_element(), h_flex().flex_shrink_0().child(back).into_any_element()];
        }

        let body = this.read.show(IconName::FolderTree, cx, |read| {
            let base = this.key.clone();
            let open = cx.listener(move |this, row: &usize, window, cx| {
                let Some(name) = this.registry.read.get().and_then(|r| r.keys.get(*row)) else { return };
                let key = if base.is_empty() { name.clone() } else { format!(r"{base}\{name}") };
                this.send(Act::OpenKey { key }, window, cx);
            });
            let keys = table("keys", t!("Chaves"), &[(t!("Chaves"), 0.)], read.keys.iter().map(|k| vec![k.clone().into()]).collect(), None, move |i, window, cx| open(&i, window, cx));
            let values = read.values.iter().map(|v| vec![if v.name.is_empty() { t!("(padrão)").into() } else { v.name.clone().into() }, v.text.clone().into(), lang::say(v.kind).into()]).collect();
            let at = self.row(read.values.iter().map(|v| &v.name));
            let values = table("values", t!("Valores"), &[(t!("Nome"), 180.), (t!("Valor"), 0.), (t!("Tipo"), 150.)], values, at, pick(cx, Act::Select));
            h_flex().size_full().min_h_0().items_stretch().gap(space::MD).child(div().w(px(240.)).flex_shrink_0().h_full().child(keys)).child(div().flex_1().min_w_0().h_full().child(values))
        });
        let mine = this.key.starts_with(ROOTS[0]);
        let chosen = self.chosen_value().filter(|v| v.plain && mine);
        let text = this.value.read(cx).value().to_string();
        let write = Act::WriteValue { key: this.key.clone(), name: chosen.map(|v| v.name.clone()).unwrap_or_default(), value: text.clone() };
        let changed = chosen.is_some_and(|v| v.text != text);
        let foot = h_flex().flex_shrink_0().gap(space::SM)
            .child(if chosen.is_some() { div().flex_1().min_w_0().child(text_input(&this.value, cx)) } else {
                muted(if mine { t!("Escolha um texto ou um número para mudar.") } else { t!("Só leitura. Aqui só se muda o que é seu, em HKEY_CURRENT_USER.") }, cx).flex_1()
            })
            .child(Button::new("undo-value", t!("Desfazer")).kind(ButtonKind::Ghost).disabled(this.undo.is_none()).on_click(press(cx, Act::UndoValue)))
            .child(Button::new("write-value", t!("Salvar valor")).disabled(!changed).on_click(press(cx, write)));
        vec![top.into_any_element(), body, foot.into_any_element()]
    }
}

#[cfg(test)]
mod tests {
    use super::parent;

    #[test]
    fn above_a_root_are_the_roots() {
        assert_eq!((parent(r"HKEY_CURRENT_USER\Software").as_str(), parent("HKEY_CURRENT_USER").as_str()), ("HKEY_CURRENT_USER", ""));
    }
}
