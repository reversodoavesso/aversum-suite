//! What Windows runs at set times.

use super::*;

impl Admin {
    pub(super) fn shown_tasks(&self, cx: &gpui::App) -> Vec<&admin::schedule::Task> {
        self.found(self.tasks.get().map_or(&[], |t| t), |t| format!("{} {}", t.path, t.about), cx)
    }

    pub(super) fn schedule_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shown = self.shown_tasks(cx);
        let at = self.row(shown.iter().map(|t| &t.path));
        let list = self.tasks.show(IconName::CalendarClock, cx, |_| {
            let rows = shown.iter().map(|t| {
                let state = if t.running { t!("Rodando") } else if !t.on { t!("Desligada") } else if t.fine { t!("Ligada") } else { t!("Falhou") };
                vec![t.name.clone().into(), state.into(), when(t.last), when(t.next)]
            }).collect();
            table("tasks", t!("Tarefas agendadas"), &[(t!("Nome"), 0.), (t!("Estado"), 110.), (t!("Última vez"), 150.), (t!("Próxima vez"), 150.)], rows, at, pick(cx, Act::Select))
        });
        let Some(t) = at.and_then(|i| shown.get(i)) else { return vec![list] };
        let about = details(t.name.clone(), [(t!("O que faz"), t.about.clone()), (t!("Onde fica"), t.path.clone())], cx);
        let foot = h_flex().flex_shrink_0().gap(space::SM).child(muted(t!("As tarefas do sistema pedem um administrador."), cx).flex_1())
            .child(Button::new("run-task", t!("Rodar agora")).kind(ButtonKind::Ghost).disabled(self.busy || !t.on || t.running).on_click(press(cx, Act::RunTask { path: t.path.clone() })))
            .child(Button::new("enable-task", if t.on { t!("Desativar") } else { t!("Ativar") }).disabled(self.busy).on_click(press(cx, Act::EnableTask { path: t.path.clone(), on: !t.on })));
        vec![list, about, foot.into_any_element()]
    }
}
