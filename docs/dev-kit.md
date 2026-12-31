# Dev kit plan

How a new app of the suite is made, how every app becomes usable by agents from its first day, and how the graphics layer
chooses its API by itself. Section 7 says what is built. Facts were read from the code and measured on
one PC on 2026-12-25; the state of the apps, sections 3 and 6, on 2026-12-26.

The four levels of section 3, the checks of section 6 and the choices of section 8 were approved on 2026-12-26.

## Current work

The [suite roadmap](roadmap.md) tracks the renderer experiment (steps 7–9), agent tooling and release checks. The [Creative checkpoint](creative-status.md) describes local MCP changes awaiting validation. Sections 1 and 2 retain the original design context.

On 2026-12-30, shortcut metadata (`Command::shortcut`), CLI execution parsing (`parse_cli_do` / `--do`), and machine-readable JSON schemas (`Command::schema`, `Info::schema`, `--commands-json`) were added in `crates/suite` and `crates/parts` (`suite` 20 passed, `parts` 4 passed, `parts --commands-json` exited 0 with 20,843 bytes of valid JSON).

## 1. Where we are

A new app today means touching these by hand:

| Place | What |
|---|---|
| `crates/apps/Cargo.toml` | A `[[bin]]` |
| `crates/apps/src/bin/<app>` | `kit::run`, `kit::open`, one instance only, settings, window place, shortcuts, texts |
| `scripts/install-suite.ps1` | The built name and the installed name |
| `crates/apps/src/bin/setup/catalog.rs` | Its line in the installer, and in `registry.rs` when it takes the place of a Windows app |
| `scripts/brand.ps1` | When the suite's name shows in it |

Two pipes showed the way for agents: `rf-win/src/statepipe.rs` (state as JSON, read only, off by default, closed to other
users) and the inherited dock's command pipe.

A build also needs Rust 1.100 or later and the Windows SDK (for `fxc.exe`). Neither is written down or checked: on the PC this was
written on, the build failed for both reasons.

## 2. The shape

| Crate | Holds | State |
|---|---|---|
| `crates/kit` | Look and controls | Built |
| `crates/suite` | What every app does besides its look: start, one instance, settings, commands, agent door, tests | Actions, risk, questions, background work, one instance, window and its place, settings. Agent door for `Read` and `Change`. Every app runs on it, the dock and the file manager as a `Desk`. The lock screen stays out |
| `crates/parts` | The apps and panels still to be built, as skeletons on the two above | 16 prototypes, including shipped counterparts |
| `crates/apps/src/bin/agent.rs` | One MCP server for the whole suite. It is a program like the others, so that it is installed with them | Built |
| `crates/xtask` | `new-app`, `doctor`, `check` | Built |

An app declares itself once. The rest is derived from it. This is how it is built in `crates/suite`:

```rust
acts! { Quiet(bool), List, Clear }

impl Part for Notices {
    type Act = Act;
    const INFO: Info = Info::panel("notices", m!("Notificações"), IconName::Bell, Group::Shell, 380., 560.)
        .commands(&[
            Command::change("quiet", "Turns do not disturb on or off").with("true"),
            Command::read("list", "Lists the notifications still there, by app"),
            Command::destructive("clear", "Takes every notification away", m!("Todas as notificações serão apagadas.")),
        ]);

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self { .. }
    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome { .. }
}
```

An action is plain data (`{"do": "quiet", "with": true}`). A button sends it with `press`, a control that gives a value with `pick`, and a
program sends the same one, which arrives in `Part::order`. There is no second path that only agents use, so it cannot fall behind.
A destructive action asks first, with what will be lost, and is refused to programs. One that was not declared is refused to all.
`suite::Entry::check` tells in a test when the declaration and the actions differ.

`Part::share` keeps one instance: what it returns goes to the window that is open, in `Part::again`. `suite::kept` and `suite::keep` read and
write a small settings file, and every window opens where it was closed.

Three more are for few apps. `Info::bare` gives the part the whole window, title bar too, as the browser needs. `Part::covered` tells it that a
question lies over it, for what the kit does not draw. `Part::prepare` reads what an answer needs and takes time, before `target` and
`act` are called. `Part::place` tells two tabs alike apart, so that a yes meant for one is not used in the other.

The dock and the file manager are not one window of ours, so they are a `Desk`: the same `INFO`, actions and rules, served by
`suite::attend`, with `target` and `act` as tasks and no window of theirs behind them. Their questions open a small window. `suite::check_desk`
is their test.

The keys of every window are the same, and `suite` presses them: Ctrl+W closes, F11 fills the screen, Ctrl+F goes to the field that
`Part::search` gives, and F5 calls `Part::reload`. A part that asked something before closing ends with `suite::close`.

Added on 2026-12-30: `Command::shortcut`, `--do` CLI parsing (`parse_cli_do` in `crates/suite/src/act.rs`, wired in `crates/suite/src/host.rs`), and machine-readable JSON schemas (`Command::schema`, `Info::schema`, `parts --commands-json`). `parts --commands` continues to print the concise summary for the 16 prototypes.

`cargo xtask new-app agenda "Agenda" calendar-days` writes the binary, its icon, its entry in the lists of the installer and of the setup, a first
window that keeps what is typed, one command and its test. What is left is told at the end: the name in the other languages, what it is for, and
the user's yes to what agents may ask of it.
`install-suite.ps1` reads the list of apps from one file instead of holding its own.
`cargo xtask doctor` checks Rust, the SDK and the shaders, and says how to put right what is missing.

## 3. Agent ready

Three levels. An app gets the first two for free.

| Level | An agent can | Comes from |
|---|---|---|
| 1. See and press | Read the window and use every control | The kit: role, name, value and a stable id on each control |
| 2. Ask | Read the app's state as data | `suite`: a `state` command |
| 3. Do | Run named commands with checked arguments, with no window in front | The app's commands |

**Level 1 works now.** The gallery was driven from outside with Windows' UI Automation alone, with no mouse. That test found
three faults, now fixed in the kit:

* A press sent by a program was turned into a click at the control's place, and hit whatever covered it. Asked for "Delete
  forever...", it chose "Delete" in a menu open over it. Controls now receive the press themselves.
* Asking a menu or a list to open did nothing.
* A program could put the keyboard behind an open dialog. The dialog takes it back, and what is behind it cannot be pressed.

### How an agent gets in

`agent -> agent.exe (MCP over stdio) -> named pipe of each running app -> the same command a button runs`

* One server for the suite, with three tools: `apps`, `commands` and `run`. It starts an app when a command needs it, and holds no
  permission: each app decides, in `suite::door`, and looks at the switches again for every request.
* The pipe is one per window, refuses remote clients and lets in the user, SYSTEM and administrators (`rf-win/src/agentpipe.rs`). An app
  that runs as administrator opens none, since any program of the user could give it orders.
* Messages have a version, a size limit and a time limit. A command that nobody waits for any more does not start.
* The switches are in the settings, under Agentes, with the text that connects an agent and the last things agents did. They are kept in
  `agents.json`; one that is missing or damaged allows nothing. The log is `agents.log`, with only the start of each argument.
* What decides that is in `Info::own`: no program sees or asks for it, not even with a question.

### What needs the user

"Can it be put back?" is not enough for an agent: turning the camera on, recording the microphone, installing a program and showing this
PC to the network can all be put back. A fourth level, `Reaches`, is for what can be undone here but not outside: it listens or watches, sends
something out, opens any file, brings a program in, or runs one. `crates/apps/commands.txt` holds the level of every action, and a test
holds each app to it.

| Level | For an agent | Log |
|---|---|---|
| `Read` | Runs, once the app is allowed. In apps with private content, that allowance is a second switch, "read contents" | No |
| `Change` | Runs | Yes, with an undo when there is one |
| `Reaches` | Asks on screen, each time. "Allow until I close the app" can be chosen, except for camera and microphone | Yes |
| `Destructive` | Asks on screen, each time, with what will be lost | Yes |

The question is drawn by the app, not by the agent, and names the target. No answer in two minutes means no. What each app gives:

| App | Runs | Asks first (`Reaches`) | Asks each time (`Destructive`) |
|---|---|---|---|
| Calculator | `calculate` | | `clear-history` |
| Clock | All of it | | |
| Planner | `list`*, `add`, `done` | `follow` (an address) | `remove`, `unfollow` |
| Editor | `read`*, `save`, `replace`, encoding, endings, `close` | `open` | `overwrite`, `discard` |
| Drawing | `new`, `write`, `size`, undo and redo, `save`, `copy` | `open` | |
| Images | `step`, edits, `save-copy` | `open` | `replace` |
| Player | All but `open` and `subtitles` | `open`, `subtitles` | |
| PDF | `page`, `find`*, `read`*, `copy` | `open`, `print`, `fill` | |
| Recorder | `list`, `stop`, `cut`, `rename` | `start` | `discard`, `delete` |
| Camera | `list`, `stop` | `take` | |
| Fonts | `list` | `open`, `install` | `remove` |
| Downloads | `list`, `pause`, `resume`, `limit`, `remove`, `clear` | `add`, `share` | `erase` |
| Nearby | `list`, `cancel`, `rename` | `visible` | `send` |
| Tasks | `list`, `list-startup`, `show-file` | `service`, `enable` | `end` |
| Administration | Lists, events*, registry* | `enable-device`, `enable-task`, `run-task`, `undo-value` | `write-value` |
| Settings | Screen, sound, mouse, power, look, lists | `install-program`, `update-program`, `bluetooth`, `device-sound`, `input-mute`, `app-notices` | `uninstall`, `cancel-print` |
| Setup | Nothing | | |

\* Private content: needs the second switch.

* `open` takes any path, and with `read` it would hand any file of the user to the agent. So it asks for each file. A folder that the user gives to
  agents, where it would not ask, is not built.
* Setup offers nothing (`Info::closed`): it decides what the PC has, and an agent has no part in that.
* Browser: `open` asks, and `tabs`* and `read-page`* run. Never passwords, history of other days, or filling and sending a form.
* Terminal: `read`* gives the lines on the screen. `propose` asks, and types a line that the user runs. It never runs one by itself.
* Dock: `windows`*, `show`, `step` and `apps` run, and `start` asks. An agent does not open the dock: it takes the taskbar's place.
* File manager: `state`*, `list`*, `search`* and `select` run; `copy`, `move` and `rename` ask once per batch, with each path and the folder;
  `delete` asks each time and goes to the recycle bin; nothing is deleted for good. Only whole paths that begin at a drive are taken.
* Notes: `list`*, `read`*, `show`, `add`, `write` and `undo` run; `remove` asks each time.
* Lock screen: nothing.

### Safety

* Off until the user turns it on, for each app.
* The risk is declared by the app and enforced in `suite`. A command with no risk does not compile, and an action that is not declared is
  refused.
* A caller cannot approve its own request (`crates/suite/src/consent.rs`, `kit::hand`). The yes takes only a click or a key that Windows says
  came from a device: not UI Automation, not a message to the window, not `SendInput`. The question begins on the no, and what is pressed
  while it comes up does not count. Linux does not tell a hand from a program, so there both levels stay refused. This is
  required before any destructive command is offered, because level 1 can press every other button.
* The question shows what the action understood, never the text of the request, and all of it: more than eight things are refused, and so is what does not fit in the window. An app
  names its things in `Part::target`, which also refuses what would not do what the question says. What it is about is looked at again after
  the yes, and a yes "until I close the app" is for the same command about the same thing. After three times no, nothing more is asked.
* The question leaves with the agent that asked it, and what nobody waits for does not run.
* Text from files, pages and messages goes back marked as content, never as instructions.
* Secrets never leave: the browser's passwords and the lock screen offer no command.
* Whatever can be undone returns an undo id.

The pipe does not protect from a program already running as the user, which can do the same without us: it can also press the switches
or write `agents.json`. The switches bind an agent that comes in through the server.

### Tests that come with it

Each app gets, from the template: every control has a name and a unique id; every command refuses bad arguments; the list of
commands matches a saved copy, so that a change is seen in review; destructive commands do not run without an answer.

## 4. The graphic kit

Filled in with this plan. All of it is in the gallery and in `crates/kit/README.md`.

| Group | Before | Added |
|---|---|---|
| Actions | Button, IconButton | MenuButton, ContextMenu, Popover, Link |
| Choices | Switch, Segmented, Slider | Checkbox, RadioGroup, Select, Stepper, Swatches, Calendar |
| Forms | Search, password and long text | `text_input`, Field with hint and error, SettingRow |
| Structure | ListRow, card, divider | Tabs, Table, tree rows, Split, Disclosure, ScrollArea, toolbar, status bar |
| Feedback | Badge, Progress, empty state | Dialog, Toasts, Banner, Spinner, skeleton |
| All | Name and role | Stable id, disabled state everywhere, presses from programs |

Left out until an app asks: submenus, editable combo box, date field, drag to reorder, charts, column resizing. The apps still use
their own menus and rows; they move to the kit one at a time.

## 5. Graphics: any API, chosen by itself

The kit and the apps never call a graphics API: they describe a scene and GPUI draws it. The work is under GPUI.

### What there is

* On Windows GPUI draws with Direct3D 11. One renderer already covers feature levels 10.1, 11.0 and 11.1, and falls to WARP, Windows'
  software renderer, when no card works. It can move between card and WARP while running.
* The place for a second renderer exists: `GraphicsRenderer` in `gpui_platform_windows/src/graphics.rs` is an `enum` with one real
  entry and about ten operations.
* `gpui_renderer_wgpu` exists and is used on Linux and the web. `wgpu` speaks Direct3D 12, Vulkan and OpenGL. The renderer asks for
  Vulkan and OpenGL today, and nothing connects it to Windows.

Measured here (RTX 4060 Ti, driver 610.88), since the glass look needs a see-through window:

| API | Window can be see-through | Text blending the renderer wants |
|---|---|---|
| Direct3D 12, plain window | No | Yes |
| Direct3D 12, through composition | Yes | Yes |
| Vulkan, plain window | Yes, on this driver | Yes |
| OpenGL | No | Yes |

One card and one driver: another may answer otherwise, so the app must ask each time and not assume.

Baseline host recorded on 2026-12-30 for future steps 7–9 benchmarking: NVIDIA GeForce RTX 4050 Laptop GPU, driver `32.0.16.1062`, AdapterRAM `4293918720` (~4 GiB), `1920x1080 @ 165 Hz`. Steps 7–9 remain proposed because `gpui_renderer_wgpu` wiring and shared textures require a custom fork of `rf-gpui` (currently pinned at `github.com/gelenmedya/rf-gpui@53f1ec86`).

### How it chooses

"Best" is the one that is right and light on this PC, not the newest. An interface draws little, so a newer API may well start
slower and take more memory and give nothing back. Nobody has measured that for us yet.

1. **Filter.** Drop what cannot show glass, blend text, or run on the card the screen is on, and what failed here before.
2. **Start** with the last good choice, or Direct3D 11 the first time. The start never waits for a test.
3. **Measure** the others later in a helper process, when the PC is idle: start time, memory, time per frame. Again only when the
   driver or the suite changes.
4. **Switch** at the next start, and only for a clear gain.
5. **Go back.** A mark is written before the first frame and removed after it. If it is still there, that API is dropped until the
   driver changes. The last resort is WARP.

A setting shows what is in use and allows Automatic, DirectX 11, DirectX 12, Vulkan or Processor.

### What makes it hard

* **It is not our repository.** GPUI comes from a pinned fork of another project. We need a fork of our own, or to send the change there.
* **Other parts use Direct3D 11 directly:** the glass effect (`rf-glass`), the player (`rf-player`) and video decoding
  (`rustdecoder`). They need shared textures first. Until then the file manager stays on Direct3D 11.
* **Text must look the same.** DirectWrite still makes the letters, but the blending is in the shaders. Compare images between
  renderers in tests.
* **Size.** `wgpu` makes every program larger. It goes behind a build feature until the measurement pays for it.

## 6. Dependencies and the finished file

`Cargo.lock` holds 1,031 packages from crates.io and 51 from git, with their exact version and hash or commit. `deny.toml` checks licences and
known flaws and sources, and leaves out three warnings with a reason. `multiple-versions` only warns and `wildcards` are allowed.

`cargo xtask check` runs the same list on this PC and in CI, and `pack-suite.ps1` refuses to write an installer when it fails:

| Check | Tells | State |
|---|---|---|
| `Cargo.lock` against the `Cargo.toml` files | The list of packages did not change by itself | Built |
| `cargo deny`: flaws, licences, sources | A known flaw, a licence we cannot use, a package from another place | Built, and runs in CI |
| `cargo vet` | A package or version that nobody looked at. Starts by taking the present list as it is and the public reviews of Mozilla, Google and others; from then on, each new one is looked at | Built. The list started on 2026-12-26 in `supply-chain`: 149 packages reviewed by others, 4 in part and 931 taken as they are |
| New package | One line in the commit: why, and what was thought of in its place | To add |
| Defender on the installer | What Windows would say of the finished file | Built |

What it does not do: `cargo vet` and `deny` know only what someone found. A package that turned bad today passes until it is reported.
So a new version waits 14 days, unless it closes a known flaw.

Signing is apart from this. Without it Windows warns whoever downloads the installer. A certificate of our own takes the warning away
only on PCs where it was installed by hand.

## 7. Order

Built: 1 to 6. What an action can undo is told by its app's own `undo` command, not by an id.

S is up to one module, M several, L a subsystem.

| # | Step | Size | Done when |
|---|---|---|---|
| 1 | `doctor`, minimum Rust in the repository, one list of apps | S | A clean PC is told exactly what it lacks |
| 1b | `check`: section 6 | S | The installer is not written when a check fails |
| 2 | `crates/suite`: start, one instance, settings; the level `Reaches`, and each action put in its place | M | Notes runs on it, with nothing lost. A test holds the table of section 3 |
| 3 | `new-app` | S | A new app opens, tests and installs with no manual edit |
| 4 | Agent door: pipe, server, switches in Settings, `Read` and `Change`, log | M | An agent lists and creates notes |
| 5 | Approval on screen, then `Reaches` and `Destructive` | M | A program cannot approve for the user |
| 6 | Move the other apps: terminal, browser, dock, file manager | M | Each has its commands and tests |
| 7 | Graphics trial: `wgpu` renderer in a window of the gallery, all three measured | M | Numbers for start, memory and frame time |
| 8 | Automatic choice, if step 7 shows a gain on some PC | L | A failing driver falls back by itself |
| 9 | Shared textures for glass and video | L | The file manager runs on any API |

Steps 1 to 6 do not depend on 7 to 9.

## 8. Recorded decisions

| Decision | Recommendation |
|---|---|
| Where the renderer work lives | A fork of our own, for steps 7 to 9 |
| Agents on or off at first | Off, with one switch per app and one for private content |
| What needs the user | The table of section 3 |
| Who uses the SDK | Only this suite at first. Its shape changes until step 6; a published one has to stay still |
| Certificate | None until the suite goes to other people; then **SignPath Foundation** (free for OSI open-source projects, mapped in `docs/updates.md` for later evaluation) or a paid CA such as Certum Open Source (~€49/year). Microsoft Azure Artifact Signing Public Trust does not currently support Brazil |
| First app on the new base | Notes: small, and easy to undo |
| Automatic choice if nothing beats Direct3D 11 | Keep Vulkan and 12 as fallbacks for PCs where 11 fails, not as the default |
