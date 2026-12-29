# Aversum Kit

The shared look and controls for every app in the suite. Built in Rust on GPUI, which draws on the
graphics card through Direct3D 11. `docs/dev-kit.md` has the plan for new apps, agents and other graphics APIs.

An app built on the kit gets a neutral glass window, light and dark modes,
keyboard focus, screen reader names and one icon set without extra work.

See everything in one window:

```
cargo run --release -p kit --example gallery
```

## Start an app

Create the app as a crate of this workspace and add it to `members` in the root `Cargo.toml`.
The workspace matters: it pins the GPUI version that the kit is built against.

```toml
[dependencies]
gpui.workspace = true
kit = { path = "../kit" }
```

```rust
use gpui::{AppContext, Context, IntoElement, ParentElement, Render, Styled, Window, div, px, size};
use kit::{Button, ButtonKind, frame, labels, tokens::space, v_flex};

struct Hello {
    count: usize,
}

impl Render for Hello {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = v_flex().flex_1().p(space::LG).gap(space::MD).child(format!("Saved {} times", self.count)).child(
            Button::new("save", "Save").kind(ButtonKind::Primary).on_click(cx.listener(|this, _, _, cx| {
                this.count += 1;
                cx.notify();
            })),
        );
        frame(labels::EN, div().child("Hello"), body, cx)
    }
}

fn main() {
    kit::run(|cx| {
        kit::open("Hello", size(px(480.), px(320.)), cx, |_, cx| cx.new(|_| Hello { count: 0 })).expect("window opens");
    });
}
```

`run` prepares the theme, icons and shortcuts. `open` creates the window and follows the system's
appearance. `frame` draws the window's ground and title bar. The text in the title bar is an element,
so tabs or a search field can go there too.

`title_bar` draws the bar alone, for a window whose body is not glass, such as one that shows a web page. Where `titled_by_system` says
that the desktop already draws a bar with the title, as a plain one of Linux may, `plain_frame` is the window without ours.
`before_closing` asks a function of yours whether the window closes, whoever drew the button. `open_fixed` is `open` for a question or a
notice: it keeps its size, has no button to fill the screen, and is not tiled.

`popup` opens a surface with no title bar that stays above other windows and off the taskbar, for a dock, a menu
or a panel. Fill its view with `Palette::window` and close it with `window.remove_window()`. `hwnd` gives a
window's Win32 handle for calls the kit does not cover. `flush` gives a popup that touches the edges of the screen square
corners, whatever the look is, and `style::moves` says whether things may slide or grow.

## One look for every app

`kit::style` holds what the user can choose: theme, accent, material (glass, Mica or solid), transparency, corners, font, text
size, animations and whether scroll bars stay in sight. It is kept in `style.json` in the
suite's folder. Every app watches that file, so a change made in one shows in all of them at once, without a restart.

```rust
style::set(cx, |s| s.clear = 70);   // from any app
let scale = style::current().text_scale();
```

Apps opened with `run`, `open` and `popup` need nothing else. An app with a loop of its own calls `style::load` before its
first window and `style::follow` with what to do after a change; `crates/rf-app/src/suite_style.rs` is an example.

`LookPanel` is that choice as a page, for any app that offers it: `cx.new(|cx| LookPanel::new(window, cx))`. The settings app
and the file manager show the same one.

The themes are in `kit::theme::THEMES`: Vidro (the neutral look), Breu, Garoa, Maré, Mata, Ipê, Barro and Jabuticaba. A theme is
the ground of the window, the card and an accent, for dark and for light. Text and status colours are the same in all of them,
and the tests measure that they read well on each. To add one, add an entry; `ThemeCards` and the panel show it.

Light and dark are Windows' own setting. The apps follow it, and other programs do too. Only Breu is dark in both.

The newest choice wins when two apps write at the same time. `SUITE_DATA_DIR` moves the folder, for tests.

## Colours

Read colours from `Palette::get(cx)` inside `render`. Never store them or write a hex value in an app:
the palette changes when the user switches mode.

| Field | Use |
|---|---|
| `window`, `pane`, `card` | Window ground, a pane inside it, an opaque floating surface |
| `text`, `text_muted` | Main text, supporting text |
| `text_faint` | Decoration and disabled labels only |
| `primary` | Glass fill of the main action, under `text` or `text_muted` |
| `accent`, `on_accent` | Marks what is on, current or in focus, and text on top of that fill |
| `hover`, `pressed`, `selected` | Interaction fills |
| `border`, `key` | Hairlines, key caps |
| `danger`, `success`, `warning` | Status |

The kit is glass and, in the neutral theme, adds no colour of its own: fills are washes of white or black, and what is behind the
window shows through. Hue only carries meaning, as in `danger`. `Palette::new` takes an accent for an app
that has a colour of its own.

A chosen accent is lightened or darkened until it can be told from the window. Text gains strength as the glass clears.

Tests hold `text`, `text_muted` and the status colours to a contrast of at least 4.5 to 1.

## Sizes

`kit::tokens` has the scale. Text and spacing follow the user's text size, corners follow the chosen
shape and strokes stay. Give a measure in pixels the same treatment with `style::current().text_scale()`.

| Module | Values |
|---|---|
| `space` | `XXS` 2, `XS` 4, `SM` 8, `MD` 12, `LG` 16 |
| `radius` | `SMALL` 6 for controls, `MEDIUM` 8 for popups, `LARGE` 12 for cards |
| `typography` | `CAPTION` 12, `BODY` 14, `LABEL` 14 semibold, `TITLE` 20 semibold, `DISPLAY` 36 |
| `icon` | `XS` 12, `SM` 14, `MD` 16, `LG` 18, `XL` 20 |
| `motion` | `QUICK` 120 ms, `STANDARD` 180 ms, `REVEAL` 350 ms |

Apply a text style with `typography::BODY.apply(div())`.

## Controls

Controls keep no state. The view passes the current value and handles the change.

| Control | Use |
|---|---|
| `Button` | An action with a label. One `Primary` per view. `compact` for a status bar |
| `IconButton` | A familiar action in a toolbar. The label becomes the tooltip |
| `ListRow` | A row in a list or sidebar, with optional subtitle, leading and trailing items, a mark that it is on, or a menu of another program |
| `Switch` | A setting that takes effect at once. `bare` leaves the text out, for a row that shows it |
| `Segmented` | Two to five choices that exclude each other |
| `Slider` | A value from 0 to 1, such as volume. Takes the pointer, the wheel and the arrow keys |
| `Keypad` | Rows of `PadKey` that share the room they are given, such as a calculator's |
| `figure` | The large number or time a window is about |
| `Tile` | A large picture to press, as in a dock: running mark, attention, a count, its own menu, places that can be dragged, and words beside it with `text` |
| `hint` | The name of a tile, in a window of its own above a surface too low for a tooltip |
| `Glance` | What just changed, for a moment, in a window of its own: a level with its bar, or a title and a line |
| `WindowCard` | A window to choose from among others: its name, a live picture or its icon, and a button that closes it |
| `plate` | Ground to press with anything on it, for what no other control draws |
| `Checkbox` | One of several things that can be on together. `mixed` when only part is |
| `Chips` | A few things of which any number can be on, in little room, such as days |
| `RadioGroup` | Choices that exclude each other and need a line each |
| `Select` | One choice out of many. Type a letter to jump to it |
| `Stepper` | A whole number in a range |
| `Swatches` | Colours to choose from, each with a name |
| `PictureCards` | A few choices that are better seen than told, as small pictures with their names |
| `ThemeCards` | The suite's themes, each drawn in its own colours |
| `LookPanel` | Everything the user can choose about the look, for a page of settings |
| `Calendar` | A month to choose a day from. `marked` puts a dot under the days that have something |
| `Link` | Goes somewhere. What changes something is a `Button` |
| `Badge` | A short status, in words as well as colour |
| `Progress`, `Spinner` | Work whose length is known, or not. `Progress::busy` is a bar for the second |
| `Pieces` | Progress that does not go from start to end: `split` for a few stretches at once, `map` for many small cells |
| `Steps` | Where one is in a sequence of pages, such as an installer's |
| `skeleton` | The shape of what is still coming |
| `Toasts` | A short notice that leaves by itself, with one action such as undo. One entity per window |
| `NoticeCard` | A notice that stays in a list until it is opened or dismissed |
| `Banner` | Something that stays true until it is dealt with |
| `Dialog` | A question over the window. An answer always ends it, and the keyboard goes back where it was. `by_hand` for one that a program asked: only a person can say yes |
| `MenuButton`, `ContextMenu` | A list of `MenuItem` beside a button, or under the pointer. `compact` for a status bar |
| `Popover` | A button that opens a panel with anything in it |
| `text_field` | Makes a field's state, once. Draw it with one of the fields below |
| `text_input`, `search_field` | A line of text, or one that filters |
| `Field`, `SettingRow` | A label over a control with a hint or an error, or beside it |
| `setting_group` | Settings that belong together, under a name |
| `History` | What a value did over the last while. One series, no legend; the pointer reads it |
| `Waveform` | A sound by how loud it is, with the place that is heard and the part that is marked. With `on_seek` it is a slider |
| `Portions` | A whole and how it is divided, each part as wide as its share and as dark as it is full |
| `password_field` | A field whose text stays hidden. Its state needs `InputState::masked` |
| `text_area` | Text of many lines. Its state needs `InputState::rows`; with `InputState::tabs`, Tab writes a tab |
| `Tabs` | The parts of a window or its open documents, which can be closed |
| `Table` | Rows and columns with sorting and selection. Builds only the rows in sight |
| `Split` | Two panes with an edge that moves |
| `CropBox` | The part of a picture to keep, marked by dragging its edges |
| `Disclosure`, `ScrollArea` | A part that opens and closes, content taller than its room (`.both()` wider too, `.track()` to move it from outside) |
| `toolbar`, `status_bar` | The first and last line of a view |
| `card`, `divider`, `section_label` | Grouping |
| `key_cap`, `key_hint` | Shortcuts in a footer |
| `empty_state` | What happened and what to do next |

`ListRow` also makes trees: give each row its `branch` and `on_toggle`.

Callbacks that receive a value take `adapt(cx.listener(...))` when they change the view.

Text fields support selection, undo, clipboard, input methods and right-to-left text.

## Programs can use it too

Screen readers, tests and agents reach every control through Windows' UI Automation. The control's id is its `AutomationId`, so keep
ids unique in a window and do not change them without a reason. A press sent this way goes to the control itself, even when something
covers it, but not to what is behind an open `Dialog`.

`Button::by_hand` is the exception: it takes a click or a key only from a device of the PC, as `kit::hand` tells, and never one that a
program made up. It is for the yes that a program must not give in the user's place. Only Windows tells the two apart: elsewhere the button
takes nothing, so look at `kit::hand::TOLD` before asking.

## Icons

The kit uses [Lucide](https://lucide.dev): one consistent line style, a wide set and a licence that
allows any use. Windows' own icon font is not used because it cannot be shipped with an app and
depends on the Windows version.

```rust
Icon::new(IconName::Folder).size(tokens::icon::MD).text_color(palette.text_muted)
```

Icons are embedded, take any colour and are drawn with a 1.75 stroke instead of Lucide's 2, which looks
lighter at 16 px. To add one:

1. Download the SVG from Lucide into `crates/rf-ui/assets/icons`.
2. Change its `stroke-width` from `2` to `1.75`.
3. Add a line to the `icons!` list in `crates/rf-ui/src/icons.rs`, in alphabetical order of the file name.
4. Run `cargo test -p rf-ui icons`.

## Languages

`kit::run` speaks the user's language. Controls take their texts ready: give them `t!("…")` of [`lang`](../lang/README.md). `kit::language_row()` is
the row that chooses the language of the suite, `CalendarNames::user()` and `labels::user()` are the words of the calendar and of the window's buttons.
Layout follows the direction of the language by itself: build with `h_flex`, paddings and margins, and place by hand only what does not turn.
What has to be placed by hand counts from where reading starts, with `from_start`. A paragraph is `kit::prose(text)`: it divides its lines right in every language.

## Keep it fast

- Use `gpui::uniform_list` for lists that can grow. It builds only the visible rows. `ListRow` has a fixed
  height, so it fits.
- Read files, folders and the network on `cx.background_executor()`. Rendering must only draw.
- Call `cx.notify()` only when something visible changed. An idle window then draws nothing.
- Ask for animation frames only while something moves.
- Windows' own list and status calls can block. `crates/apps` shows how the dock keeps them off the interface
  thread.
- Prepare strings and sorted lists when the data changes, not in `render`.
- Open the window first, and read what fills it after. `kit::run` draws the first frames without waiting for the graphics card
  when the card is slow to start: a small app is seen in about 0.1 s in place of 0.35. It is for programs with one window. One with
  several uses `kit::run_many`, which waits. `SUITE_FAST_START=0` or `1` forces either, to measure.

Read a file of settings with `kit::files::read_json`: a damaged one is kept beside it as `.damaged`, not written over.

## Rules for new controls

- Take colours from `Palette` and sizes from `tokens`.
- Build pressable controls on `pressable`, which adds the focus ring, the accessible name and the id.
- Take clicks with `on_press`, not `on_click`, and answer `on_expand` or `on_number` when the control opens or holds a number.
- Never show state through colour alone.
- Add the control to the gallery and check it in light and dark modes, and with the keyboard only.

## Use it outside this workspace

Copy `crates/kit`, `crates/lang`, `crates/lang-macros` and `crates/rf-ui`, then copy `[workspace.dependencies]` and `[patch.crates-io]` from the
root `Cargo.toml`. Both crates need the patched GPUI revision listed there. Keep the credits below.

## Credits

The projects behind the kit. `THIRD-PARTY-NOTICES.md`, which goes with the installed suite, has their notices too.

- Text editing, scrolling, window frame and base sizes: `rf-ui` from
  [rustyfiles](https://github.com/gelenmedya/rustyfiles), MIT, © 2026 Özer Güzel.
- Dark and light colour values: [Wisp](https://github.com/SumirSeth/wisp), MIT, © 2026 Sumir Seth.
- Icons: [Lucide](https://github.com/lucide-icons/lucide), ISC, with icons from Feather, MIT.
  Full text in `crates/rf-ui/assets/icons/LICENSE-LUCIDE`.
- GPUI: Apache-2.0, © Zed Industries.
