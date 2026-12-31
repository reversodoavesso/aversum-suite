//! The queue of the links and what goes around it: how many come at once and in which order, the hours when the queue goes and
//! those with another speed, what the PC does when all is over, a folder whose torrents are taken by themselves, links that are
//! copied, the hash of a file and a look of the antivirus at it.

use std::{collections::HashSet, hash::{Hash, Hasher}, path::{Path, PathBuf}, sync::atomic::AtomicBool, time::Instant};

use gpui::{AnyElement, ClipboardItem};
use kit::{Banner, Field, MenuItem, Select, card, text_input};
use system::after::After;

use super::*;

/// How many links come at once when the user did not say.
pub const AT_ONCE: usize = 3;
pub const AT_ONCES: [usize; 6] = [1, 2, 3, 4, 6, 8];
/// The PC is told to sleep or shut down this long after all ended, unless the user cancels.
pub const COUNTDOWN: u64 = 60;
/// Where the files of the watched folder go once they were taken.
pub const TAKEN: &str = "Adicionados";

/// Some hours of every day: from `from` to before `to`, across midnight when `to` is smaller. The same hour twice is all day.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hours {
    pub on: bool,
    pub from: u8,
    pub to: u8,
    /// Which of [`LIMITS`], for the hours of another speed.
    pub limit: usize,
}

impl Hours {
    pub fn holds(&self, hour: u8) -> bool {
        self.on && match self.from.cmp(&self.to) {
            std::cmp::Ordering::Equal => true,
            std::cmp::Ordering::Less => (self.from..self.to).contains(&hour),
            std::cmp::Ordering::Greater => hour >= self.from || hour < self.to,
        }
    }
}

/// The limit of all at an hour, in bytes a second.
pub fn limit_at(slow: &Hours, usual: usize, hour: u8) -> u64 {
    let which = if slow.holds(hour) { slow.limit } else { usual };
    LIMITS.get(which).copied().unwrap_or(0) * 1024 * 1024
}

/// Whether what waits in the queue may start at an hour.
pub fn open_at(hours: &Hours, hour: u8) -> bool {
    !hours.on || hours.holds(hour)
}

fn hour_now() -> u8 {
    jiff::Timestamp::now().to_zoned_datetime(jiff::tz::TimeZone::system()).hour() as u8
}

/// The links that start now: those that wait, by their place, while fewer than `most` go.
pub fn next_up(links: &[link::Kept], going: &HashSet<u64>, failed: &HashSet<u64>, most: usize) -> Vec<u64> {
    let mut waiting: Vec<&link::Kept> = links.iter().filter(|l| l.queued && !l.whole && !going.contains(&l.id) && !failed.contains(&l.id)).collect();
    waiting.sort_by_key(|l| (l.order, l.id));
    waiting.into_iter().take(most.saturating_sub(going.len())).map(|l| l.id).collect()
}

/// A link that is worth offering, of what was copied: one line, a magnet link or an address of a file.
pub fn offered(text: &str) -> Option<String> {
    let text = text.trim();
    if text.len() > 4096 || text.contains(['\n', '\r', ' ']) {
        return None;
    }
    if text.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("magnet:?")) && text.contains("xt=urn:bt") {
        return Some(text.into());
    }
    let url = url::Url::parse(text).ok().filter(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some())?;
    let name = url.path_segments()?.next_back()?.to_ascii_lowercase();
    const KINDS: [&str; 24] = ["zip", "7z", "rar", "gz", "xz", "bz2", "zst", "tar", "iso", "img", "exe", "msi", "msix", "deb", "rpm", "appimage", "dmg", "pdf", "epub", "mp4", "mkv", "mp3", "flac", "torrent"];
    let kind = name.rsplit_once('.').map(|(_, k)| k)?;
    (KINDS.contains(&kind) || metalink::is(text)).then(|| text.into())
}

fn mark(text: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

/// The files of the watched folder that may be taken, moved into its [`TAKEN`] folder so that they are not taken twice. Leaves alone
/// one that changed in the last seconds: it may still be written. Blocks: never on the thread of the window.
pub fn watched(folder: &Path, settled: std::time::Duration) -> Vec<PathBuf> {
    let Ok(list) = std::fs::read_dir(folder) else { return Vec::new() };
    let into = folder.join(TAKEN);
    list.flatten().map(|e| e.path()).filter(|p| {
        let kind = p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
        let still = std::fs::metadata(p).ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|age| age >= settled);
        p.is_file() && matches!(kind.as_str(), "torrent" | "meta4" | "metalink") && still
    }).filter_map(|p| {
        std::fs::create_dir_all(&into).ok()?;
        let name = p.file_name()?.to_string_lossy().into_owned();
        let to = link::free(&into, &name, Path::exists);
        std::fs::rename(&p, &to).ok().map(|()| to)
    }).collect()
}

/// The card that shows and checks the hash of one file.
pub struct Check {
    pub name: String,
    pub path: PathBuf,
    pub field: Entity<InputState>,
    /// Its SHA-256, once read.
    pub sha256: Option<Result<String, String>>,
    /// What the check said: the same or not.
    pub said: Option<bool>,
    pub busy: bool,
}

impl Downloads {
    pub(crate) fn most_at_once(&self) -> usize {
        if self.kept.at_once == 0 { AT_ONCE } else { self.kept.at_once }
    }

    /// Starts what waits, when there is room and it is the time for it.
    pub(crate) fn queue(&mut self) {
        if !open_at(&self.kept.hours, hour_now()) {
            return;
        }
        let going: HashSet<u64> = self.runs.keys().copied().collect();
        let failed: HashSet<u64> = self.failed.keys().copied().collect();
        for id in next_up(&self.kept.links, &going, &failed, self.most_at_once()) {
            self.run(id);
        }
    }

    /// The limit of all, by the hour.
    pub(crate) fn apply_limit(&mut self) {
        let limit = limit_at(&self.kept.slow, self.kept.limit, hour_now());
        if self.limit.swap(limit, Relaxed) != limit && let Some(e) = &self.engine {
            e.limit(limit);
        }
    }

    /// Something still comes, or waits for its turn.
    fn still_going(&self) -> bool {
        !self.runs.is_empty() || self.kept.links.iter().any(|l| l.queued && !l.whole && !self.failed.contains_key(&l.id))
            || self.items.iter().any(|i| i.torrent && !i.mine && matches!(i.state, State::Going | State::Checking))
    }

    /// Called every second: the queue, the hours, the end of all, the watched folder and what was copied.
    pub(crate) fn every_second(&mut self, cx: &mut Context<Self>) {
        self.seconds = self.seconds.wrapping_add(1);
        self.apply_limit();
        self.queue();
        if let Some(after) = self.after {
            let going = self.still_going();
            self.armed |= going;
            match (&self.ending, going) {
                (Some(_), true) => self.ending = None,
                (None, false) if self.armed => self.ending = Some(Instant::now()),
                (Some(at), false) if at.elapsed().as_secs() >= COUNTDOWN => self.after_now(after, cx),
                _ => {}
            }
        }
        if self.seconds % 10 == 0 && !self.kept.watch.as_os_str().is_empty() && !self.scanning {
            self.scanning = true;
            let folder = self.kept.watch.clone();
            job(cx, move || watched(&folder, std::time::Duration::from_secs(3)), |this, found, cx| {
                this.scanning = false;
                for path in found {
                    let text = path.display().to_string();
                    if metalink::is(&text) {
                        this.add_metalink(text, None, cx);
                    } else {
                        this.look(Wish { from: torrent::Given::Text(text), into: None, private: false, sort: None, auto: true }, cx);
                    }
                }
            });
        }
        if self.kept.clipboard && !self.hidden && self.seconds % 2 == 0 {
            // Read and forgotten: only a mark of it stays, so that the same is not offered twice, and nothing of it is written.
            let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
            let now = mark(&text);
            if now != self.copied_mark {
                self.copied_mark = now;
                self.copied = offered(&text).filter(|l| !self.kept.links.iter().any(|k| k.url == *l));
            }
        }
    }

    fn after_now(&mut self, after: After, cx: &mut Context<Self>) {
        (self.after, self.ending, self.armed) = (None, None, false);
        if alone() {
            return cx.emit(Note::Done(t!("Neste modo de teste o PC não é desligado.").into()));
        }
        job(cx, move || system::after::perform(after), |_, done, cx| if let Err(e) = done {
            cx.emit(Note::Refused(Refusal::Failed(tf!("O Windows não aceitou: {e}"))));
        });
    }

    /// A Metalink, from the web or from a file: its first file with its mirrors and hash.
    pub(crate) fn add_metalink(&mut self, from: String, into: Option<PathBuf>, cx: &mut Context<Self>) {
        let sort = self.next.take().unwrap_or_default();
        job(cx, move || {
            let text = if from.starts_with("http://") || from.starts_with("https://") {
                let mut answer = net::outside().0.get(&from).call().map_err(|e| tf!("O Metalink não veio: {e}"))?;
                answer.body_mut().with_config().limit(1024 * 1024).read_to_string().map_err(|e| tf!("O Metalink não veio: {e}"))?
            } else {
                std::fs::read_to_string(&from).map_err(|e| tf!("O Metalink não pôde ser lido: {e}"))?
            };
            metalink::read(&text).ok_or_else(|| t!("Este arquivo não é um Metalink com um endereço da web.").to_owned())
        }, move |this, read, cx| match read {
            Ok(file) => {
                let id = this.kept.links.iter().map(|l| l.id).max().unwrap_or(0) + 1;
                let order = this.kept.links.iter().map(|l| l.order).max().unwrap_or(0) + 1;
                let mut urls = file.urls.into_iter();
                let url = urls.next().unwrap_or_default();
                this.kept.links.push(link::Kept { id, url, mirrors: urls.collect(), named: file.name, sum: file.sum, sort, folder: into.unwrap_or_default(), queued: true, order, ..Default::default() });
                this.queue();
                this.keep();
                this.tick(cx);
            }
            Err(why) => cx.emit(Note::Refused(Refusal::Failed(why))),
        });
    }

    pub(crate) fn queue_act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        let saves = saves(&act);
        match act {
            Act::AtOnce(which) => {
                self.kept.at_once = AT_ONCES.get(which).copied().unwrap_or(AT_ONCE);
                self.keep();
            }
            Act::QueueFirst { ref id } | Act::QueueLast { ref id } if link_id(id).is_some() => {
                let first = matches!(act, Act::QueueFirst { .. });
                let orders = self.kept.links.iter().map(|l| l.order);
                let order = if first { orders.min().unwrap_or(0) - 1 } else { orders.max().unwrap_or(0) + 1 };
                if let Some(l) = self.kept.links.iter_mut().find(|l| Some(l.id) == link_id(&id)) {
                    l.order = order;
                }
                self.keep();
            }
            Act::LinkLimit { id, which } => if let Some(l) = self.kept.links.iter_mut().find(|l| Some(l.id) == link_id(&id)) {
                l.limit = LIMITS.get(which).copied().unwrap_or(0) * 1024 * 1024;
                if let Some(run) = self.runs.get(&l.id) {
                    run.own.store(l.limit, Relaxed);
                }
                self.keep();
            },
            Act::HoursOn { on } => self.kept.hours.on = on,
            Act::HoursFrom(h) => self.kept.hours.from = h.min(23) as u8,
            Act::HoursTo(h) => self.kept.hours.to = h.min(23) as u8,
            Act::SlowOn { on } => self.kept.slow.on = on,
            Act::SlowFrom(h) => self.kept.slow.from = h.min(23) as u8,
            Act::SlowTo(h) => self.kept.slow.to = h.min(23) as u8,
            Act::SlowLimit(which) => self.kept.slow.limit = which.min(LIMITS.len() - 1),
            Act::After(which) => {
                self.after = match which {
                    1 => Some(After::Sleep),
                    2 => Some(After::ShutDown),
                    _ => None,
                };
                (self.ending, self.armed) = (None, self.still_going());
                if self.after.is_some() && !self.armed {
                    return failed(t!("Nada está baixando agora: escolha isto quando houver downloads."));
                }
            }
            Act::AfterCancel => (self.after, self.ending, self.armed) = (None, None, false),
            Act::AfterNow => if let Some(after) = self.after {
                self.after_now(after, cx);
            },
            Act::WatchFolder => self.folder(cx, |this, path| {
                this.kept.watch = path;
                this.keep();
            }),
            Act::WatchOff => self.kept.watch = PathBuf::new(),
            Act::Clipboard { on } => {
                self.kept.clipboard = on;
                (self.copied, self.copied_mark) = (None, 0);
            }
            Act::ClipTake => if let Some(link) = self.copied.take() {
                return self.add(&link, None, cx);
            },
            Act::ClipDrop => self.copied = None,
            Act::Hash { id } => {
                let Some(item) = self.items.iter().find(|i| i.id == id && i.ready() && i.path.is_file()) else { return failed(t!("Só um arquivo que está no disco tem hash.")) };
                let field = text_field(t!("Cole aqui o hash que o site informa (SHA-256 ou SHA-512)"), window, cx);
                let path = item.path.clone();
                self.check = Some(Check { name: item.name.clone(), path: path.clone(), field, sha256: None, said: None, busy: true });
                job(cx, move || link::hash_file(&path, link::Kind::Sha256, &AtomicBool::new(false)).map_err(|e| e.to_string()), |this, got, _| if let Some(c) = &mut this.check {
                    (c.sha256, c.busy) = (Some(got), false);
                });
            }
            Act::HashCheck => {
                let Some(c) = &mut self.check else { return done() };
                let Some((kind, want)) = link::sum_said(&c.field.read(cx).value()) else { return failed(t!("Isto não parece um hash SHA-256 ou SHA-512.")) };
                let known = c.sha256.as_ref().and_then(|s| s.as_ref().ok()).filter(|_| kind == link::Kind::Sha256).cloned();
                if let Some(got) = known {
                    c.said = Some(got == format!("{}:{want}", kind.name()));
                } else {
                    c.busy = true;
                    let path = c.path.clone();
                    job(cx, move || link::hash_file(&path, kind, &AtomicBool::new(false)).map(|got| got == format!("{}:{want}", kind.name())), |this, same, cx| {
                        if let Some(c) = &mut this.check {
                            c.busy = false;
                            match same {
                                Ok(same) => c.said = Some(same),
                                Err(e) => cx.emit(Note::Refused(Refusal::Failed(e.to_string()))),
                            }
                        }
                    });
                }
            }
            Act::HashCopy => if let Some(Some(Ok(hash))) = self.check.as_ref().map(|c| &c.sha256) {
                cx.write_to_clipboard(ClipboardItem::new_string(hash.trim_start_matches("sha256:").to_owned()));
                cx.emit(Note::Done(t!("Hash copiado").into()));
            },
            Act::HashClose => self.check = None,
            Act::Scan { id } => {
                let Some(item) = self.items.iter().find(|i| i.id == id && i.ready() && !i.missing) else { return done() };
                let (path, name) = (item.path.clone(), item.name.clone());
                cx.emit(Note::Done(tf!("O Microsoft Defender está verificando {name}").into()));
                job(cx, move || system::scan::file(&path), move |_, verdict, cx| match verdict {
                    Ok(system::scan::Verdict::Clean) => cx.emit(Note::Done(tf!("O Microsoft Defender não achou ameaças em {name}").into())),
                    Ok(system::scan::Verdict::Threat) => cx.emit(Note::Refused(Refusal::Failed(tf!("O Microsoft Defender achou uma ameaça em {name}. Veja a Segurança do Windows.")))),
                    Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("A verificação não terminou: {e}")))),
                });
            }
            _ => {}
        }
        if saves {
            self.keep();
        }
        done()
    }

    /// The more actions of a link that is still coming: its place in the queue and its own limit.
    pub(crate) fn link_menu(&self, item: &Item, cx: &mut Context<Self>) -> Vec<MenuItem> {
        let Some(l) = link_id(&item.id).and_then(|n| self.kept.links.iter().find(|l| l.id == n)) else { return Vec::new() };
        let mut menu = vec![
            MenuItem::separator(),
            MenuItem::new(t!("Primeiro da fila")).icon(IconName::ArrowUp).on_click(press(cx, Act::QueueFirst { id: item.id.clone() })),
            MenuItem::new(t!("Último da fila")).icon(IconName::ArrowDown).on_click(press(cx, Act::QueueLast { id: item.id.clone() })),
            MenuItem::separator(),
        ];
        let own = l.limit / (1024 * 1024);
        menu.extend(LIMITS.iter().enumerate().map(|(which, mb)| {
            let label = if *mb == 0 { t!("Sem limite próprio").to_owned() } else { tf!("Limite próprio: {mb} MB/s") };
            MenuItem::new(label).checked(own == *mb).on_click(press(cx, Act::LinkLimit { id: item.id.clone(), which }))
        }));
        menu
    }

    /// The more actions of something that is ready: its hash and the antivirus.
    pub(crate) fn ready_menu(&self, item: &Item, cx: &mut Context<Self>) -> Vec<MenuItem> {
        let file = !item.many && !item.missing;
        let mut menu = vec![MenuItem::new(t!("Conferir o hash")).icon(IconName::ShieldCheck).disabled(!file).on_click(press(cx, Act::Hash { id: item.id.clone() }))];
        if self.antivirus {
            menu.push(MenuItem::new(t!("Verificar com o Microsoft Defender")).icon(IconName::ShieldCheck).disabled(item.missing).on_click(press(cx, Act::Scan { id: item.id.clone() })));
        }
        menu
    }

    /// The banners over the list: the end of all, and a link that was copied.
    pub(crate) fn queue_banners(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut shown = Vec::new();
        if let (Some(after), Some(at)) = (self.after, &self.ending) {
            let left = COUNTDOWN.saturating_sub(at.elapsed().as_secs());
            let text = match after {
                After::Sleep => tf!("Os downloads terminaram. O PC vai suspender em {left} s."),
                After::ShutDown => tf!("Os downloads terminaram. O PC vai desligar em {left} s."),
            };
            shown.push(Banner::new("after", text, Tone::Warning)
                .action(Button::new("after-now", t!("Agora")).on_click(press(cx, Act::AfterNow)))
                .action(Button::new("after-cancel", t!("Cancelar")).kind(ButtonKind::Primary).on_click(press(cx, Act::AfterCancel)))
                .into_any_element());
        }
        if let Some(link) = &self.copied {
            let name = url::Url::parse(link).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_else(|| t!("link magnet").to_owned());
            shown.push(Banner::new("copied", tf!("Baixar o link que você copiou, de {name}?"), Tone::Neutral)
                .action(Button::new("clip-drop", t!("Ignorar")).on_click(press(cx, Act::ClipDrop)))
                .action(Button::new("clip-take", t!("Baixar")).kind(ButtonKind::Primary).on_click(press(cx, Act::ClipTake)))
                .into_any_element());
        }
        if let Some(c) = &self.check {
            let hash = match &c.sha256 {
                None => muted(t!("Lendo o arquivo..."), cx).into_any_element(),
                Some(Err(e)) => muted(tf!("O arquivo não pôde ser lido: {e}"), cx).into_any_element(),
                Some(Ok(h)) => row().child(div().flex_1().min_w_0().truncate().child(h.trim_start_matches("sha256:").to_owned()))
                    .child(IconButton::new("hash-copy", IconName::Copy, t!("Copiar")).on_click(press(cx, Act::HashCopy))).into_any_element(),
            };
            let said = c.said.map(|same| if same { Badge::new(t!("Confere"), Tone::Success) } else { Badge::new(t!("Não confere: o arquivo não é o que o site publicou"), Tone::Danger) });
            shown.push(card(cx).child(v_flex().gap(space::SM)
                .child(row().child(div().flex_1().min_w_0().child(section_label(tf!("SHA-256 de {}", c.name), cx))).child(IconButton::new("hash-close", IconName::X, t!("Fechar")).on_click(press(cx, Act::HashClose))))
                .child(hash)
                .child(row().child(div().flex_1().child(Field::new(t!("Hash esperado"), text_input(&c.field, cx))))
                    .child(Button::new("hash-check", if c.busy { t!("Lendo...") } else { t!("Conferir") }).disabled(c.busy).on_click(press(cx, Act::HashCheck))))
                .children(said)).into_any_element());
        }
        shown
    }

    /// The preferences of the queue.
    pub(crate) fn queue_prefs(&self, cx: &mut Context<Self>) -> AnyElement {
        let hours: Vec<String> = (0..24).map(|h| format!("{h}h")).collect();
        let speeds = LIMITS.map(|l| if l == 0 { t!("Sem limite").to_owned() } else { format!("{l} MB/s") });
        let at_once = AT_ONCES.iter().position(|n| *n == self.most_at_once());
        let (q, s) = (&self.kept.hours, &self.kept.slow);
        let span = |id: &'static str, from: u8, to: u8, on_from: fn(usize) -> Act, on_to: fn(usize) -> Act, cx: &mut Context<Self>| row()
            .child(div().w(px(90.)).child(Select::new(id, t!("Das"), hours.clone(), Some(from as usize)).on_select(pick(cx, on_from))))
            .child(muted(t!("até"), cx))
            .child(div().w(px(90.)).child(Select::new(SharedString::from(format!("{id}-to")), t!("Até"), hours.clone(), Some(to as usize)).on_select(pick(cx, on_to))));
        let watch = if self.kept.watch.as_os_str().is_empty() { t!("Nenhuma").to_owned() } else { self.kept.watch.display().to_string() };
        let mut rows = vec![
            SettingRow::new(t!("Downloads ao mesmo tempo"), Select::new("at-once", t!("Downloads ao mesmo tempo"), AT_ONCES.map(|n| n.to_string()), at_once).on_select(pick(cx, Act::AtOnce)))
                .about(t!("Os outros esperam na fila, na ordem que você escolher.")).into_any_element(),
            SettingRow::new(t!("Começar a fila só em um horário"), Switch::new("hours-on", t!("Começar a fila só em um horário"), q.on).bare().on_change(pick(cx, |on| Act::HoursOn { on })))
                .about(t!("Fora dele, o que está na fila espera. O que já começou continua.")).into_any_element(),
        ];
        if q.on {
            rows.push(SettingRow::new(t!("Horário da fila"), span("hours", q.from, q.to, Act::HoursFrom, Act::HoursTo, cx)).into_any_element());
        }
        rows.push(SettingRow::new(t!("Outro limite de velocidade em um horário"), Switch::new("slow-on", t!("Outro limite de velocidade em um horário"), s.on).bare().on_change(pick(cx, |on| Act::SlowOn { on }))).into_any_element());
        if s.on {
            rows.push(SettingRow::new(t!("Horário do outro limite"), span("slow", s.from, s.to, Act::SlowFrom, Act::SlowTo, cx)).into_any_element());
            rows.push(SettingRow::new(t!("Limite neste horário"), Select::new("slow-limit", t!("Limite neste horário"), speeds, Some(s.limit)).on_select(pick(cx, Act::SlowLimit))).into_any_element());
        }
        rows.push(SettingRow::new(t!("Pasta observada"), row().gap(space::XS)
            .children((!self.kept.watch.as_os_str().is_empty()).then(|| IconButton::new("watch-off", IconName::X, t!("Parar de observar")).on_click(press(cx, Act::WatchOff))))
            .child(Button::new("watch-folder", t!("Escolher")).on_click(press(cx, Act::WatchFolder))))
            .about(tf!("{watch}. Um .torrent ou .meta4 posto nela começa sozinho, com todos os arquivos, e vai para a pasta {TAKEN}.")).into_any_element());
        rows.push(SettingRow::new(t!("Oferecer links copiados"), Switch::new("clipboard", t!("Oferecer links copiados"), self.kept.clipboard).bare().on_change(pick(cx, |on| Act::Clipboard { on })))
            .about(t!("Com a janela aberta, um link de arquivo ou magnet que você copiar aparece aqui para baixar. O que você copia não é guardado nem registrado.")).into_any_element());
        kit::setting_group(t!("Fila"), rows, cx).into_any_element()
    }
}

/// Whether an act of the queue changes what is written down, and its arm does not write it itself.
fn saves(act: &Act) -> bool {
    matches!(act, Act::HoursOn { .. } | Act::HoursFrom(_) | Act::HoursTo(_) | Act::SlowOn { .. } | Act::SlowFrom(_) | Act::SlowTo(_) | Act::SlowLimit(_) | Act::WatchOff | Act::Clipboard { .. })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hours_go_across_midnight() {
        let night = Hours { on: true, from: 23, to: 6, limit: 1 };
        assert!(night.holds(23) && night.holds(0) && night.holds(5) && !night.holds(6) && !night.holds(12));
        let day = Hours { on: true, from: 8, to: 18, limit: 0 };
        assert!(day.holds(8) && day.holds(17) && !day.holds(18) && !day.holds(7));
        assert!(Hours { on: true, from: 4, to: 4, limit: 0 }.holds(15), "the same hour twice is all day");
        assert!(!Hours { on: false, ..night.clone() }.holds(0));
        assert_eq!(limit_at(&night, 0, 2), 1024 * 1024);
        assert_eq!(limit_at(&night, 3, 12), 5 * 1024 * 1024);
        assert!(open_at(&Hours::default(), 3) && !open_at(&day, 3));
    }

    #[test]
    fn the_queue_starts_the_first_ones_while_there_is_room() {
        let link = |id, order, queued| link::Kept { id, order, queued, ..Default::default() };
        let links = [link(1, 5, true), link(2, 1, true), link(3, 3, false), link(4, 2, true), link(5, 0, true)];
        let going = HashSet::from([9]);
        assert_eq!(next_up(&links, &going, &HashSet::from([5]), 3), [2, 4], "the failed one and the stopped one wait");
        assert_eq!(next_up(&links, &HashSet::from([1, 2, 4]), &HashSet::new(), 3), Vec::<u64>::new());
    }

    #[test]
    fn only_a_link_of_a_file_is_offered() {
        assert_eq!(offered(" https://a.example/x/imagem.iso ").as_deref(), Some("https://a.example/x/imagem.iso"));
        assert!(offered("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567").is_some());
        assert!(offered("https://a.example/lista.meta4").is_some());
        for not in ["https://a.example/", "https://a.example/pagina.html", "senha secreta", "ftp://a.example/a.zip", "https://a.example/a.zip\nhttps://b.example/b.zip", "magnet:?dn=x"] {
            assert!(offered(not).is_none(), "{not}");
        }
    }

    #[test]
    fn a_watched_folder_gives_its_torrents_once() {
        let folder = std::env::temp_dir().join(format!("lioz-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["a.torrent", "b.META4", "c.txt"] {
            std::fs::write(folder.join(name), "x").unwrap();
        }
        assert!(watched(&folder, std::time::Duration::from_secs(3600)).is_empty(), "too new");
        let mut found = watched(&folder, std::time::Duration::ZERO);
        found.sort();
        assert_eq!(found, [folder.join(TAKEN).join("a.torrent"), folder.join(TAKEN).join("b.META4")]);
        assert!(watched(&folder, std::time::Duration::ZERO).is_empty() && folder.join("c.txt").exists());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
