//! The desktop itself: wallpaper, icons and their menu.

use suite::prelude::*;

acts! {
    Icons(bool),
    Wallpaper { path: String },
    Arrange,
}

pub struct Icons;

impl EventEmitter<Note> for Icons {}

impl Part for Icons {
    type Act = Act;
    const INFO: Info = Info::app("desktop", "Área de trabalho", IconName::Image, Group::Desktop, 720., 480.)
        .step("5.1", "rf-win: desktop (items, wallhost, wallpaper, watching); rf-app/src/shell/desktop to move to the kit")
        .commands(&[
            Command::change("icons", "Shows the icons of the desktop, or hides them").with("true"),
            Command::change("wallpaper", "Changes the wallpaper").with(r#"{"path":"C:\\Imagens\\mar.jpg"}"#),
            Command::change("arrange", "Puts the icons in order"),
        ]);

    fn new(_: &mut Window, _: &mut Context<Self>) -> Self {
        Self
    }

    fn act(&mut self, _: Act, _: &mut Window, _: &mut Context<Self>) -> Outcome {
        later()
    }
}

impl Render for Icons {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        column().child(not_built(IconName::Image, "Só aparece quando o Explorer não é o shell.", cx))
    }
}
