//! The web pages. Microsoft's WebView2 draws each one in a child window of ours.
//!
//! Everything here runs on the interface thread, where WebView2 lives, and nothing waits: work ends in a callback.
//! A call can run the window procedure before it returns, so make calls while the app is not being updated. What a
//! page tells arrives as an `Event`, for the same reason.

use anyhow::{Context as _, Result, anyhow};
use futures::channel::{mpsc::UnboundedSender, oneshot};
use std::path::Path;
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        UI::Input::KeyboardAndMouse::{GetKeyState, SetFocus, VK_CONTROL, VK_MENU, VK_SHIFT},
    },
    core::{BOOL, HSTRING, PCWSTR, PWSTR},
};
use zeroize::Zeroizing;

use crate::Act;

pub type TabId = u64;

pub enum Event {
    Title(TabId, String),
    Source(TabId, String),
    History(TabId, bool, bool),
    Loading(TabId, bool),
    /// The page wants another window. Give it one with `Popup::answer`.
    Popup(Popup),
    Close(TabId),
    Fullscreen(TabId, bool),
    Command(Act),
    /// The picture of the site, as a PNG. Empty when it has none.
    Picture(TabId, Vec<u8>),
    /// The page took the keyboard.
    Focused(TabId),
    /// A form with a password was sent on the page at `url`.
    Submitted { tab: TabId, url: String, user: String, pass: Zeroizing<String> },
    Crashed(TabId),

}

type Sender = UnboundedSender<Event>;

pub struct Popup {
    args: ICoreWebView2NewWindowRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
}

impl Popup {
    /// The new page keeps its link to the one that opened it, which "sign in with" windows need.
    pub fn answer(self, page: Option<&Page>) {
        // SAFETY: COM calls on the thread that owns these objects.
        unsafe {
            if let Some(page) = page {
                report("popup", self.args.SetNewWindow(&page.web));
            }
            report("popup", self.args.SetHandled(true));
            report("popup", self.deferral.Complete());
        }
    }
}

fn report(what: &str, result: windows::core::Result<()>) {
    if let Err(e) = result {
        eprintln!("{what}: {e}");
    }
}

/// Read a text that the callee allocates.
fn text(get: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> String {
    let mut out = PWSTR::null();
    match get(&mut out) {
        Ok(()) => take_pwstr(out),
        Err(_) => String::new(),
    }
}

fn flag(get: impl FnOnce(*mut BOOL) -> windows::core::Result<()>) -> bool {
    let mut out = BOOL(0);
    get(&mut out).is_ok() && out.as_bool()
}

/// Shared by every page. `dir` keeps cookies and the cache.
pub async fn environment(dir: &Path) -> Result<ICoreWebView2Environment> {
    let (tell, told) = oneshot::channel();
    let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, env| {
        let _ = tell.send(result.map(|()| env));
        Ok(())
    }));
    let options: ICoreWebView2EnvironmentOptions = CoreWebView2EnvironmentOptions::default().into();
    // SAFETY: the strings live until the call returns, which copies them.
    unsafe { CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &HSTRING::from(dir), &options, &handler) }?;
    told.await.context("no answer")??.context("no environment")
}

#[derive(Clone)]
pub struct Page {
    controller: ICoreWebView2Controller,
    web: ICoreWebView2,
}

impl Page {
    /// A page that shows nothing yet, hidden. `downloads` is where what it downloads goes, from now on also for the others.
    pub async fn new(env: &ICoreWebView2Environment, parent: isize, id: TabId, downloads: &Path, events: Sender) -> Result<Self> {
        let (tell, told) = oneshot::channel();
        let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, controller| {
            let _ = tell.send(result.map(|()| controller));
            Ok(())
        }));
        // SAFETY: COM calls on the thread that owns these objects; the window outlives its pages.
        let controller = unsafe {
            env.CreateCoreWebView2Controller(HWND(parent as _), &handler)?;
            told.await.context("no answer")??.context("no controller")?
        };
        let page = unsafe {
            controller.SetIsVisible(false)?;
            Self { web: controller.CoreWebView2()?, controller }
        };
        page.listen(id, events)?;
        let folder = windows::core::Interface::cast::<ICoreWebView2_13>(&page.web)
            .and_then(|w| unsafe { w.Profile()?.SetDefaultDownloadFolderPath(&HSTRING::from(downloads)) });
        report("the folder of the downloads", folder);
        // Before the first page, so that no form is missed.
        let (tell, told) = oneshot::channel();
        let handler = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |result, _| {
            let _ = tell.send(result);
            Ok(())
        }));
        unsafe { page.web.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(WATCH), &handler) }?;
        told.await.map_err(|_| anyhow!("no answer"))??;
        Ok(page)
    }

    fn listen(&self, id: TabId, events: Sender) -> Result<()> {
        let mut token = 0;
        let send = move |events: &Sender, e: Event| {
            let _ = events.unbounded_send(e);
            Ok(())
        };
        // SAFETY: COM calls on the thread that owns these objects. Each handler is kept alive by the page.
        unsafe {
            let settings = self.web.Settings()?;
            if let Ok(settings) = windows::core::Interface::cast::<ICoreWebView2Settings4>(&settings) {
                // Passwords have one home, the vault.
                settings.SetIsPasswordAutosaveEnabled(false)?;
            }
            settings.SetAreHostObjectsAllowed(false)?;

            let to = events.clone();
            self.web.add_DocumentTitleChanged(&DocumentTitleChangedEventHandler::create(Box::new(move |web, _| {
                let Some(web) = web else { return Ok(()) };
                send(&to, Event::Title(id, text(|p| web.DocumentTitle(p))))
            })), &mut token)?;

            let to = events.clone();
            self.web.add_SourceChanged(&SourceChangedEventHandler::create(Box::new(move |web, _| {
                let Some(web) = web else { return Ok(()) };
                send(&to, Event::Source(id, text(|p| web.Source(p))))
            })), &mut token)?;

            if let Ok(web) = windows::core::Interface::cast::<ICoreWebView2_15>(&self.web) {
                let to = events.clone();
                web.add_FaviconChanged(&FaviconChangedEventHandler::create(Box::new(move |web, _| {
                    let Some(web) = web else { return Ok(()) };
                    let to = to.clone();
                    let done = GetFaviconCompletedHandler::create(Box::new(move |result, stream| {
                        result?;
                        send(&to, Event::Picture(id, stream.map(|s| read_all(&s)).unwrap_or_default()))
                    }));
                    windows::core::Interface::cast::<ICoreWebView2_15>(&web)?.GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, &done)
                })), &mut token)?;
            }

            let to = events.clone();
            self.web.add_HistoryChanged(&HistoryChangedEventHandler::create(Box::new(move |web, _| {
                let Some(web) = web else { return Ok(()) };
                send(&to, Event::History(id, flag(|p| web.CanGoBack(p)), flag(|p| web.CanGoForward(p))))
            })), &mut token)?;

            let to = events.clone();
            self.web.add_NavigationStarting(&NavigationStartingEventHandler::create(Box::new(move |_, _| {
                send(&to, Event::Loading(id, true))
            })), &mut token)?;

            let to = events.clone();
            self.web.add_NavigationCompleted(&NavigationCompletedEventHandler::create(Box::new(move |_, _| {
                send(&to, Event::Loading(id, false))
            })), &mut token)?;

            let to = events.clone();
            self.web.add_WindowCloseRequested(&WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                send(&to, Event::Close(id))
            })), &mut token)?;

            let to = events.clone();
            self.web.add_ContainsFullScreenElementChanged(&ContainsFullScreenElementChangedEventHandler::create(Box::new(move |web, _| {
                let Some(web) = web else { return Ok(()) };
                send(&to, Event::Fullscreen(id, flag(|p| web.ContainsFullScreenElement(p))))
            })), &mut token)?;

            let to = events.clone();
            self.web.add_ProcessFailed(&ProcessFailedEventHandler::create(Box::new(move |_, args| {
                let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND_UTILITY_PROCESS_EXITED;
                if let Some(args) = args {
                    args.ProcessFailedKind(&mut kind)?;
                }
                // The others are started again without us.
                if matches!(kind, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED | COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED) {
                    return send(&to, Event::Crashed(id));
                }
                Ok(())
            })), &mut token)?;

            let to = events.clone();
            self.web.add_NewWindowRequested(&NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                if !flag(|p| args.IsUserInitiated(p)) {
                    return args.SetHandled(true);
                }
                let deferral = args.GetDeferral()?;
                send(&to, Event::Popup(Popup { args, deferral }))
            })), &mut token)?;

            let to = events.clone();
            self.web.add_WebMessageReceived(&WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                #[derive(serde::Deserialize)]
                struct Sent {
                    user: String,
                    pass: String,
                }
                let Some(args) = args else { return Ok(()) };
                let said = Zeroizing::new(text(|p| args.TryGetWebMessageAsString(p)));
                // Any page can write to us. The worst it can do is offer to save a password for its own address,
                // which WebView2 tells and the page cannot forge.
                let Ok(sent) = serde_json::from_str::<Sent>(&said) else { return Ok(()) };
                if sent.pass.is_empty() || sent.pass.len() > 1000 || sent.user.len() > 1000 {
                    return Ok(());
                }
                send(&to, Event::Submitted { tab: id, url: text(|p| args.Source(p)), user: sent.user, pass: sent.pass.into() })
            })), &mut token)?;

            let to = events.clone();
            self.controller.add_GotFocus(&FocusChangedEventHandler::create(Box::new(move |_, _| {
                send(&to, Event::Focused(id))
            })), &mut token)?;

            let to = events;
            self.controller.add_AcceleratorKeyPressed(&AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let (mut kind, mut key) = (COREWEBVIEW2_KEY_EVENT_KIND_KEY_UP, 0);
                args.KeyEventKind(&mut kind)?;
                args.VirtualKey(&mut key)?;
                if !matches!(kind, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN | COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN) {
                    return Ok(());
                }
                let down = |key: u16| GetKeyState(i32::from(key)) < 0;
                let Some(act) = Act::from_key(&key_name(key), down(VK_CONTROL.0), down(VK_SHIFT.0), down(VK_MENU.0)) else {
                    return Ok(());
                };
                args.SetHandled(true)?;
                send(&to, Event::Command(act))
            })), &mut token)?;
        }
        Ok(())
    }

    pub fn go(&self, url: &str) {
        report("open", unsafe { self.web.Navigate(&HSTRING::from(url)) });
    }

    pub fn back(&self) {
        report("back", unsafe { self.web.GoBack() });
    }

    pub fn forward(&self) {
        report("forward", unsafe { self.web.GoForward() });
    }

    pub fn reload(&self) {
        report("reload", unsafe { self.web.Reload() });
    }

    pub fn stop(&self) {
        report("stop", unsafe { self.web.Stop() });
    }

    /// The engine's own list of downloads, over the page.
    pub fn downloads(&self) {
        report("downloads", windows::core::Interface::cast::<ICoreWebView2_9>(&self.web).and_then(|w| unsafe { w.OpenDefaultDownloadDialog() }));
    }

    /// In physical pixels of the parent window.
    pub fn place(&self, area: RECT) {
        report("size", unsafe { self.controller.SetBounds(area) });
    }

    pub fn show(&self, visible: bool) {
        report("show", unsafe { self.controller.SetIsVisible(visible) });
    }

    pub fn focus(&self) {
        report("focus", unsafe { self.controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) });
    }

    pub fn close(&self) {
        report("close", unsafe { self.controller.Close() });
    }

    /// The words the page shows, or nothing when it does not answer. What is typed in its fields is not among them.
    pub async fn words(&self) -> String {
        let (tell, told) = oneshot::channel();
        let handler = ExecuteScriptCompletedHandler::create(Box::new(move |result, said| {
            let _ = tell.send(result.ok().and_then(|()| serde_json::from_str::<String>(&said).ok()).unwrap_or_default());
            Ok(())
        }));
        report("read", unsafe { self.web.ExecuteScript(&HSTRING::from(WORDS), &handler) });
        told.await.unwrap_or_default()
    }

    /// Write a login into the page, if it still is at `origin`. False when there is no field for it.
    pub async fn fill(&self, origin: &str, user: &str, pass: &str) -> bool {
        let code = Zeroizing::new(format!("({FILL})({},{},{})", quoted(origin).as_str(), quoted(user).as_str(), quoted(pass).as_str()));
        let (tell, told) = oneshot::channel();
        let handler = ExecuteScriptCompletedHandler::create(Box::new(move |result, said| {
            let _ = tell.send(result.is_ok() && said == "true");
            Ok(())
        }));
        report("fill", unsafe { self.web.ExecuteScript(&HSTRING::from(code.as_str()), &handler) });
        told.await.unwrap_or(false)
    }
}

/// A small picture. Larger ones are cut and then not read as a picture.
fn read_all(stream: &windows::Win32::System::Com::IStream) -> Vec<u8> {
    const MOST: usize = 512 * 1024;
    let (mut out, mut part) = (Vec::new(), [0u8; 4096]);
    while out.len() < MOST {
        let mut n = 0;
        // SAFETY: at most the length of `part` is written to it.
        let read = unsafe { stream.Read(part.as_mut_ptr().cast(), part.len() as u32, Some(&mut n)) };
        if read.is_err() || n == 0 {
            break;
        }
        out.extend_from_slice(&part[..n as usize]);
    }
    out
}

/// A JavaScript string with this text and nothing else in it.
fn quoted(text: &str) -> Zeroizing<String> {
    Zeroizing::new(serde_json::Value::from(text).to_string())
}

/// Give the keyboard back to our own window, after a page had it.
pub fn focus_window(hwnd: isize) {
    // SAFETY: a handle that is gone makes the call fail and nothing else.
    let _ = unsafe { SetFocus(Some(HWND(hwnd as _))) };
}

/// The name GPUI gives the same key.
fn key_name(key: u32) -> String {
    match key {
        0x30..=0x39 | 0x41..=0x5A => char::from(key as u8).to_ascii_lowercase().to_string(),
        0x09 => "tab".into(),
        0x25 => "left".into(),
        0x27 => "right".into(),
        0x70..=0x7B => format!("f{}", key - 0x6F),
        _ => String::new(),
    }
}

/// Tells when a form with a password is sent. It keeps its own way to send, so that the page cannot listen in.
const WATCH: &str = r#"(() => {
    if (window !== window.top || !window.chrome?.webview) return;
    const post = window.chrome.webview.postMessage.bind(window.chrome.webview);
    let last = '';
    const tell = () => {
        const all = [...document.querySelectorAll('input')];
        const pass = all.filter(e => e.type === 'password' && e.value).pop();
        if (!pass) return;
        const near = pass.form ? all.filter(e => e.form === pass.form) : all;
        const user = near.slice(0, near.indexOf(pass)).reverse().find(e => ['text', 'email', 'tel'].includes(e.type) && e.value);
        const said = JSON.stringify({ user: user ? user.value : '', pass: pass.value });
        if (said !== last) { last = said; post(said); }
    };
    addEventListener('submit', tell, true);
    addEventListener('click', e => { if (e.isTrusted && e.target.closest?.('button, input[type=submit], [role=button]')) tell(); }, true);
    addEventListener('keydown', e => { if (e.key === 'Enter' && e.target.type === 'password') tell(); }, true);
})()"#;

/// The first ones: a page may have no end.
const WORDS: &str = "String(document.body?.innerText ?? '').slice(0, 100000)";

/// Only fields the user can see are written to: a hidden one would collect a password unnoticed.
const FILL: &str = r#"(origin, user, pass) => {
    if (location.origin !== origin) return false;
    const seen = e => {
        const box = e.getBoundingClientRect(), style = getComputedStyle(e);
        return box.width > 1 && box.height > 1 && style.visibility !== 'hidden' && Number(style.opacity) > 0.1 && !e.disabled && !e.readOnly;
    };
    const write = (e, text) => {
        e.focus();
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(e, text);
        e.dispatchEvent(new Event('input', { bubbles: true }));
        e.dispatchEvent(new Event('change', { bubbles: true }));
    };
    const all = [...document.querySelectorAll('input')].filter(seen);
    const secret = all.find(e => e.type === 'password');
    const plain = all.filter(e => ['text', 'email', 'tel'].includes(e.type));
    const name = secret
        ? plain.filter(e => e.form === secret.form && all.indexOf(e) < all.indexOf(secret)).pop()
        : plain.find(e => e.type === 'email' || /user|email|login/i.test(e.autocomplete + ' ' + e.name + ' ' + e.id));
    if (name && user) write(name, user);
    if (secret) write(secret, pass);
    return Boolean(secret || (name && user));
}"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_cannot_leave_its_quotes() {
        assert_eq!(quoted(r#"a"b\c"#).as_str(), r#""a\"b\\c""#);
        assert_eq!(quoted("a\nb").as_str(), r#""a\nb""#);
    }

    #[test]
    fn keys_have_the_same_name_on_both_sides() {
        for (key, name) in [(0x54, "t"), (0x31, "1"), (0x09, "tab"), (0x25, "left"), (0x74, "f5"), (0x7A, "f11"), (0x10, "")] {
            assert_eq!(key_name(key), name);
        }
    }
}
