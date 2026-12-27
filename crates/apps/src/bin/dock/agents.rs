//! What agents may ask of the dock: the open windows and the installed apps.

use gpui::{App, AppContext, Task};
use rf_win::{
    apps::App as Installed,
    switcher::{self, ComRoute, Options, activate::{Win32Ops, activate}},
};
use serde_json::json;
use suite::{Command, Desk, Group, Info, Outcome, Refusal};
use kit::IconName;

use crate::{bar::TheBar, side};

suite::acts! {
    /// The open windows.
    Windows,
    /// Brings one of them to the front, by its number.
    Show(isize),
    /// Moves the window in front to a side of the screen, as Win and an arrow do.
    Step(String),
    /// The installed apps.
    Apps,
    /// Starts one of them, by its id.
    Start(String),
}

pub struct Agents;

fn listed(id: &str) -> Result<Installed, Refusal> {
    let all = rf_win::apps::list().map_err(|e| Refusal::Failed(format!("{e:#}")))?;
    all.into_iter().find(|a| a.id == id).ok_or_else(|| Refusal::Unknown(format!("installed app with the id {id}: ask for apps first")))
}

fn windows() -> Vec<(isize, String)> {
    switcher::list(ComRoute::OwnThread, Options::default()).items.into_iter().map(|w| (w.hwnd, w.title)).collect()
}

fn work(act: Act) -> Outcome {
    match act {
        Act::Windows => Ok(windows().into_iter().map(|(id, title)| json!({ "id": id, "title": title })).collect()),
        Act::Show(id) => {
            // Only what the first command tells: any other handle is not a window of the user.
            if !windows().iter().any(|(w, _)| *w == id) {
                return Err(Refusal::Unknown(format!("open window {id}")));
            }
            activate(&mut Win32Ops, id);
            Ok(().into())
        }
        Act::Apps => {
            let all = rf_win::apps::list().map_err(|e| Refusal::Failed(format!("{e:#}")))?;
            Ok(all.into_iter().map(|a| json!({ "id": a.id, "name": a.name })).collect())
        }
        Act::Start(id) => rf_win::apps::launch(&listed(&id)?).map(|()| ().into()).map_err(|e| Refusal::Failed(format!("{e:#}"))),
        Act::Step(_) => Ok(().into()),
    }
}

impl Desk for Agents {
    type Act = Act;
    const INFO: Info = Info::app("dock", "Dock", IconName::PanelBottom, Group::Shell, 1., 1.)
        .commands(&[
            Command::read("windows", "Lists the open windows: number and title").private(),
            Command::change("show", "Brings an open window to the front, by its number").with("66318"),
            Command::change("step", "Moves the window in front to a side of the screen: left, right, up or down").with(r#""left""#),
            Command::read("apps", "Lists the installed apps: id and name"),
            Command::reaches("start", "Starts an installed app, by its id", m!("Este aplicativo será aberto.")).with(r#""Microsoft.WindowsCalculator_8wekyb3d8bbwe!App""#),
        ])
        .built();

    fn target(act: Act, cx: &mut App) -> Task<Result<Vec<String>, Refusal>> {
        let Act::Start(id) = act else { return Task::ready(Ok(Vec::new())) };
        // Its name may be anything, and the id tells which one it is.
        cx.background_spawn(async move { listed(&id).map(|a| vec![a.name, a.id]) })
    }

    fn act(act: Act, cx: &mut App) -> Task<Outcome> {
        if let Act::Step(to) = &act {
            let Some(side) = side(to) else { return Task::ready(Err(Refusal::Wrong("left, right, up or down".into()))) };
            if let Some(bar) = cx.try_global::<TheBar>().and_then(|b| b.0.upgrade()) {
                bar.read(cx).step(side);
            }
        }
        cx.background_spawn(async move { work(act) })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_declaration_fits_the_actions() {
        suite::check_desk::<super::Agents>().unwrap();
    }
}
