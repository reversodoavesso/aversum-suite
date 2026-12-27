//! What makes the screen easier to see and to use.

use super::*;

const TOOLS: [(&str, &str, &str); 3] = [
    (m!("Lupa"), m!("Aumenta uma parte da tela"), "magnify.exe"),
    (m!("Narrador"), m!("Lê em voz alta o que está na tela"), "narrator.exe"),
    (m!("Teclado na tela"), m!("Digita com o mouse"), "osk.exe"),
];

pub fn open_tool(i: usize, cx: &mut Context<Settings>) -> Outcome {
    let (_, _, file) = TOOLS.get(i).ok_or_else(|| Refusal::Wrong(i.to_string()))?;
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let file = Path::new(&root).join("System32").join(file);
    launch(cx, move || rf_win::shell::open(&file));
    done()
}

impl Settings {
    pub(super) fn access_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let animations = self.input.as_ref().map(|(_, i)| {
            let about = match kit::style::current().motion {
                kit::style::Motion::System => t!("Nas janelas do Windows e dos aplicativos"),
                _ => t!("Os nossos aplicativos não seguem esta escolha: eles têm a deles em Aparência"),
            };
            SettingRow::new(t!("Animações"), Switch::new("animations", t!("Animações"), i.animations).bare().on_change(pick(cx, Act::Animations))).about(about).into_any_element()
        });
        let tools = TOOLS.iter().enumerate().map(|(i, (name, about, _))| {
            SettingRow::new(lang::say(name), Button::new(("tool", i), t!("Abrir")).on_click(press(cx, Act::Tool(i)))).about(lang::say(about)).into_any_element()
        });
        let (sight, tools) = (std::iter::once(self.text_row(cx)).chain(animations).collect::<Vec<_>>(), tools.collect::<Vec<_>>());
        vec![setting_group(t!("Visão"), sight, cx).into_any_element(), setting_group(t!("Ferramentas do Windows"), tools, cx).into_any_element()]
    }
}
