//! Opens the parts for whoever builds them. It is not installed.
//!
//! `parts` shows the list, `parts <id>` opens one, `parts --list` and `parts --commands` print.

use gpui::{AppContext, Context, IntoElement, ParentElement, Render, Styled, Window, px, size};
use kit::{ListRow, Toasts, Tone, frame, labels, section_label, tokens::space, v_flex};
use parts::{ALL, find};
use suite::{Group, Risk, page};

const GROUPS: [(Group, &str); 6] = [
    (Group::Shell, "Dock e painéis"),
    (Group::Windows, "Janelas e teclado"),
    (Group::System, "Sistema"),
    (Group::Apps, "Aplicativos"),
    (Group::Desktop, "Sem o Explorer"),
    (Group::Admin, "Administração"),
];

struct List {
    toasts: gpui::Entity<Toasts>,
}

impl Render for List {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let groups = GROUPS.map(|(group, title)| {
            let rows = ALL.iter().filter(|e| e.info.group == group).map(|e| {
                ListRow::new(e.info.id, e.info.title).icon(e.info.icon).subtitle(format!("Roadmap {}", e.info.step.replace(' ', ", "))).on_click(cx.listener(move |this, _, _, cx| {
                    if let Err(why) = (e.open)(cx) {
                        this.toasts.update(cx, |t, cx| t.show(format!("{why:#}"), Tone::Danger, cx));
                    }
                }))
            });
            v_flex().gap(space::XS).child(section_label(title, cx)).children(rows)
        });
        let body = v_flex().flex_1().min_h_0().child(page(v_flex().children(groups))).child(self.toasts.clone());
        frame(labels::user(), "Partes em construção", body, cx)
    }
}

/// What programs will be able to ask for.
fn commands() -> serde_json::Value {
    let of = |e: &'static suite::Entry| {
        e.info.commands.iter().map(move |c| {
            let (risk, lost) = match c.risk {
                Risk::Read => ("read", None),
                Risk::Change => ("change", None),
                Risk::Reaches(asks) => ("reaches", Some(asks)),
                Risk::Destructive(lost) => ("destructive", Some(lost)),
            };
            let example: serde_json::Value = serde_json::from_str(c.example).unwrap_or_default();
            serde_json::json!({ "name": format!("{}.{}", e.info.id, c.name), "about": c.about, "risk": risk, "asks": lost, "example": example })
        })
    };
    ALL.iter().flat_map(of).collect()
}

fn main() {
    let arg = std::env::args().nth(1);
    match arg.as_deref() {
        Some("--list") => {
            for e in ALL {
                println!("{:<12} {:<10} {:<34} {}", e.info.id, e.info.step, e.info.title, e.info.base);
            }
        }
        Some("--commands") => println!("{:#}", commands()),
        Some("--commands-json") => {
            let schemas: Vec<serde_json::Value> = ALL.iter().map(|e| e.info.schema()).collect();
            println!("{}", serde_json::to_string_pretty(&schemas).unwrap_or_else(|_| "[]".into()));
        }
        Some(id) => {
            let Some(part) = find(id) else {
                eprintln!("no part is called {id}; see --list");
                std::process::exit(2);
            };
            kit::run(|cx| (part.open)(cx).expect("open the part"));
        }
        None => kit::run(|cx| {
            kit::open("Partes em construção", size(px(420.), px(640.)), cx, |_, cx| {
                cx.new(|cx| List { toasts: cx.new(|_| Toasts::new("Fechar")) })
            })
            .expect("open the list");
        }),
    }
}
