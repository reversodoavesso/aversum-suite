//! The time and the keyboards. Changing them stays with Windows, which asks for an administrator.

use super::*;
use rf_win::inputlang;

fn zone() -> String {
    use windows::Win32::System::Time::{DYNAMIC_TIME_ZONE_INFORMATION, GetDynamicTimeZoneInformation};
    let mut z = DYNAMIC_TIME_ZONE_INFORMATION::default();
    unsafe { GetDynamicTimeZoneInformation(&mut z) };
    String::from_utf16_lossy(&z.StandardName).trim_end_matches('\0').to_owned()
}

impl Settings {
    pub(super) fn enter_language(&mut self, cx: &mut Context<Self>) {
        job(cx, || {
            inputlang::layouts().into_iter().map(|l| format!("{}, {}", inputlang::language_name(inputlang::lang_id(l)), inputlang::layout_name(l))).collect()
        }, |this, all, _| this.layouts = all);
        self.live.push(Box::new(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(apps::clock().next).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        })));
    }

    pub(super) fn language_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let now = apps::clock();
        let mut groups = vec![setting_group(t!("Idioma"), [kit::language_row()], cx).into_any_element(), setting_group(t!("Data e hora"), [fact(t!("Agora"), format!("{}, {}", now.time, now.long), cx), fact(t!("Fuso horário"), zone(), cx)], cx).into_any_element()];
        if !self.layouts.is_empty() {
            groups.push(setting_group(t!("Teclados"), self.layouts.iter().map(|l| fact(l.clone(), "", cx)).collect::<Vec<_>>(), cx).into_any_element());
        }
        groups
    }
}
