//! A picture of the screen, of a window or of a part, and marking it up.

use suite::prelude::*;

acts! {
    Mode(usize),
    Delay(i64),
    Take { mode: usize, delay: i64 },
    Copy,
    Save,
}

pub struct Shot {
    mode: usize,
    delay: i64,
}

impl EventEmitter<Note> for Shot {}

impl Part for Shot {
    type Act = Act;
    const INFO: Info = Info::app("shot", "Captura de tela", IconName::Crop, Group::Windows, 640., 480.)
        .step("2.7", "rf-win: snip (capture, geometry, clipboard, saving). Marking up from hypersnip (MIT), shared with the image viewer and `draw`")
        .moves(&["mode", "delay"])
        .commands(&[
            Command::change("take", "Takes a picture: mode 0 a part, 1 a window, 2 the screen; delay in seconds").with(r#"{"mode":2,"delay":0}"#),
            Command::change("copy", "Copies the picture"),
            Command::change("save", "Saves the picture in the folder for screenshots"),
        ]);

    fn new(_: &mut Window, _: &mut Context<Self>) -> Self {
        Self { mode: 0, delay: 0 }
    }

    fn act(&mut self, act: Act, _: &mut Window, _: &mut Context<Self>) -> Outcome {
        match act {
            Act::Mode(mode) => self.mode = mode,
            Act::Delay(delay) => self.delay = delay,
            _ => return later(),
        }
        done()
    }
}

impl Render for Shot {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        column()
            .child(row()
                .child(Segmented::new("mode", ["Área", "Janela", "Tela"], self.mode).on_select(pick(cx, Act::Mode)))
                .child(kit::Stepper::new("delay", "Espera", self.delay, 0..=10).unit("s").on_change(pick(cx, Act::Delay)))
                .child(div().flex_1())
                .child(Button::new("take", "Capturar").kind(ButtonKind::Primary).icon(IconName::Camera).on_click(press(cx, Act::Take { mode: self.mode, delay: self.delay }))))
            .child(div().flex_1().child(not_built(IconName::Crop, "A imagem fica aqui para marcar, copiar, salvar ou arrastar.", cx)))
    }
}
