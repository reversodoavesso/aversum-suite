//! Local users and groups (`lusrmgr.msc`). Passwords and Microsoft accounts stay with Windows.

use super::*;
use rf_win::admin::users::{self, LocalGroup, LocalUser};

pub struct UsersState {
    pub view: usize,
    pub users: Feed<Vec<LocalUser>>,
    pub groups: Feed<Vec<LocalGroup>>,
}

impl Default for UsersState {
    fn default() -> Self {
        Self { view: 0, users: Feed::Loading, groups: Feed::Loading }
    }
}

fn current_username() -> String {
    std::env::var("USERNAME").unwrap_or_default()
}

impl Admin {
    pub(super) fn read_users(&mut self, cx: &mut Context<Self>) {
        job(cx, || (users::read_users(), users::read_groups()), |this, (u, g), _| {
            this.users.users = Feed::Ready(u);
            this.users.groups = Feed::Ready(g);
        });
    }

    pub(super) fn shown_users(&self, cx: &gpui::App) -> Vec<&LocalUser> {
        let Some(all) = self.users.users.get() else {
            return Vec::new();
        };
        let wanted = apps::fold(self.search.read(cx).value().trim());
        all.iter()
            .filter(|u| {
                wanted.is_empty()
                    || {
                        let hay = apps::fold(&format!("{} {} {}", u.name, u.full_name, u.comment));
                        wanted.split_whitespace().all(|w| hay.contains(w))
                    }
            })
            .collect()
    }

    pub(super) fn shown_groups(&self, cx: &gpui::App) -> Vec<&LocalGroup> {
        let Some(all) = self.users.groups.get() else {
            return Vec::new();
        };
        let wanted = apps::fold(self.search.read(cx).value().trim());
        all.iter()
            .filter(|g| {
                wanted.is_empty()
                    || {
                        let hay = apps::fold(&format!("{} {}", g.name, g.comment));
                        wanted.split_whitespace().all(|w| hay.contains(w))
                    }
            })
            .collect()
    }

    pub(super) fn users_act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::UsersView(v) => {
                self.users.view = v.min(1);
                self.selected = None;
            }
            Act::SetUserEnabled { name, on } => {
                return self.change(window, cx, move || users::set_enabled(&name, on));
            }
            _ => {}
        }
        done()
    }

    pub(super) fn users_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let switcher = Segmented::new(
            "users-view",
            [t!("Contas locais"), t!("Grupos")],
            self.users.view,
        )
        .on_select(pick(cx, Act::UsersView));

        if self.users.view == 1 {
            let shown = self.shown_groups(cx);
            let list = self.users.groups.show(IconName::Users, cx, |_| {
                let rows = shown
                    .iter()
                    .map(|g| vec![g.name.clone().into(), g.comment.clone().into()])
                    .collect();
                table(
                    "local-groups",
                    t!("Grupos"),
                    &[(t!("Grupo"), 220.), (t!("Descrição"), 0.)],
                    rows,
                    self.row(shown.iter().map(|g| &g.name)),
                    pick(cx, Act::Select),
                )
            });
            return vec![
                h_flex().flex_shrink_0().child(switcher).into_any_element(),
                v_flex().flex_1().min_h_0().child(list).into_any_element(),
            ];
        }

        let shown = self.shown_users(cx);
        let chosen = self
            .selected
            .as_ref()
            .and_then(|sel| shown.iter().find(|u| u.name == *sel).copied());
        let me = current_username();

        let list = self.users.users.show(IconName::Users, cx, |_| {
            let rows = shown
                .iter()
                .map(|u| {
                    let kind = if u.admin { t!("Administrador") } else { t!("Padrão") };
                    let state = if u.enabled { t!("Ativa") } else { t!("Desativada") };
                    vec![
                        u.name.clone().into(),
                        u.full_name.clone().into(),
                        kind.into(),
                        state.into(),
                        u.groups.join(", ").into(),
                    ]
                })
                .collect();
            table(
                "local-users",
                t!("Contas locais"),
                &[
                    (t!("Usuário"), 150.),
                    (t!("Nome completo"), 160.),
                    (t!("Tipo"), 120.),
                    (t!("Estado"), 100.),
                    (t!("Grupos"), 0.),
                ],
                rows,
                self.row(shown.iter().map(|u| &u.name)),
                pick(cx, Act::Select),
            )
        });

        let detail_card = chosen.map(|u| {
            let is_me = u.name.eq_ignore_ascii_case(&me);
            let name = u.name.clone();
            let next_on = !u.enabled;
            let btn_label = if u.enabled { t!("Desativar") } else { t!("Ativar") };
            h_flex()
                .flex_shrink_0()
                .gap(space::SM)
                .items_end()
                .child(
                    div().flex_1().min_w_0().child(details(
                        u.name.clone(),
                        [
                            (t!("Nome completo"), u.full_name.clone()),
                            (t!("Grupos"), u.groups.join(", ")),
                            (t!("Descrição"), u.comment.clone()),
                        ],
                        cx,
                    )),
                )
                .child(
                    Button::new("toggle-user", btn_label)
                        .disabled(self.busy || is_me)
                        .on_click(press(cx, Act::SetUserEnabled { name, on: next_on })),
                )
                .into_any_element()
        });

        let mut elements = vec![
            h_flex().flex_shrink_0().child(switcher).into_any_element(),
            v_flex().flex_1().min_h_0().child(list).into_any_element(),
        ];
        elements.extend(detail_card);
        elements.push(
            muted(t!("Senhas e contas Microsoft ficam com o Windows."), cx)
                .flex_shrink_0()
                .into_any_element(),
        );
        elements
    }
}
