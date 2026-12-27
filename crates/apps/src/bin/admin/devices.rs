//! The hardware and what is wrong with it.

use super::*;
use rf_win::admin::devices::Device;

/// The problems a person can do something about. Windows counts more than fifty.
fn problem(d: &Device) -> String {
    match d.problem {
        0 => String::new(),
        1 | 28 => t!("Sem driver instalado").into(),
        10 | 43 => t!("Não funciona: parou com um erro").into(),
        12 => t!("Falta um recurso que outro dispositivo usa").into(),
        14 => t!("Reinicie o PC para terminar").into(),
        18 | 19 | 31 | 37 | 39 => t!("O driver não carrega. Instale de novo").into(),
        22 => t!("Desligado").into(),
        24 | 45 => t!("Não está conectado").into(),
        52 => t!("O driver não tem assinatura válida").into(),
        n => tf!("Problema {n}"),
    }
}

impl Admin {
    pub(super) fn shown_devices(&self, cx: &gpui::App) -> Vec<&Device> {
        self.found(self.devices.get().map_or(&[], |d| d), |d| format!("{} {} {}", d.name, d.kind, d.maker), cx)
    }

    pub(super) fn devices_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shown = self.shown_devices(cx);
        let at = self.row(shown.iter().map(|d| &d.id));
        let list = self.devices.show(IconName::Cpu, cx, |_| {
            let rows = shown.iter().map(|d| {
                let name = if d.name.is_empty() { t!("Dispositivo sem nome").to_owned() } else { d.name.clone() };
                vec![name.into(), if d.problem == 0 { t!("Funciona").into() } else { problem(d).into() }, d.kind.clone().into()]
            }).collect();
            table("devices", t!("Dispositivos"), &[(t!("Nome"), 0.), (t!("Estado"), 190.), (t!("Tipo"), 210.)], rows, at, pick(cx, Act::Select))
        });
        let Some(d) = at.and_then(|i| shown.get(i)) else { return vec![list] };
        let about = details(d.name.clone(), [(t!("Fabricante"), d.maker.clone()), (t!("Driver"), d.driver.clone()), (t!("Problema"), problem(d)), (t!("Identificação"), d.id.clone())], cx);
        let act = Act::EnableDevice { id: d.id.clone(), on: d.off };
        let foot = h_flex().flex_shrink_0().gap(space::SM).child(muted(t!("O Windows pede um administrador para ligar ou desligar."), cx).flex_1())
            .child(Button::new("enable-device", if d.off { t!("Ativar") } else { t!("Desativar") }).disabled(self.busy || !(d.off || d.stops)).on_click(press(cx, act)));
        vec![list, about, foot.into_any_element()]
    }
}
