//! Do not disturb, and which apps may show notices.

use super::*;
use rf_win::{control::notices, toasts::mute};

impl Settings {
    pub(super) fn enter_notices(&mut self, cx: &mut Context<Self>) {
        self.read_quiet(cx);
        self.read_senders(cx);
    }

    fn read_quiet(&mut self, cx: &mut Context<Self>) {
        job(cx, || !mute::banners_enabled(), |this, quiet, _| this.quiet = Some(quiet));
    }

    fn read_senders(&mut self, cx: &mut Context<Self>) {
        job(cx, notices::senders, |this, all, _| this.senders = Feed::Ready(all));
    }

    pub(super) fn notices_act(&mut self, act: Act, cx: &mut Context<Self>) {
        match act {
            Act::Quiet(on) => {
                self.quiet = None;
                self.change(cx, move || {
                    apps::ring::set_quiet(on);
                    Ok(())
                }, Self::read_quiet);
            }
            Act::AppNotices { id, on } => self.change(cx, move || notices::allow(&id, on), Self::read_senders),
            _ => {}
        }
    }

    pub(super) fn notices_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let quiet = SettingRow::new(t!("Não perturbe"), Switch::new("quiet", t!("Não perturbe"), self.quiet == Some(true)).bare().disabled(self.quiet.is_none()).on_change(pick(cx, Act::Quiet)))
            .about(t!("Os avisos ficam na lista, sem aparecer na tela nem tocar")).icon(IconName::BellOff);
        let mut groups = vec![setting_group(t!("Todos"), [quiet.into_any_element()], cx).into_any_element()];
        if let Some(all) = self.senders.get().filter(|a| !a.is_empty()) {
            let rows = all.iter().enumerate().map(|(i, s)| {
                let id = s.id.clone();
                SettingRow::new(s.name.clone(), Switch::new(("sender", i), s.name.clone(), s.allowed).bare().on_change(pick(cx, move |on| Act::AppNotices { id: id.clone(), on }))).into_any_element()
            });
            groups.push(setting_group(t!("Por aplicativo"), rows.collect::<Vec<_>>(), cx).into_any_element());
        }
        groups
    }
}
