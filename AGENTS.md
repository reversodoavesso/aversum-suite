# Working on Aversum

Aversum is our own suite of light Windows apps and creative tools with one shared look, built on
a fork of an MIT-licensed file manager. Credits are in `crates/kit/README.md`, `LICENSE` and
`THIRD-PARTY-NOTICES.md`: keep them.

## Rules

- Code, comments, docs and commit messages are in English. The interface is written in Brazilian Portuguese inside `t!`, `tf!`, `tn!` or
  `m!`, and shown in the user's language: `crates/lang/README.md`. A new text goes into every file of `crates/lang/words`.
- No name of a project we build on appears in the interface. `scripts/brand.ps1` applies the name:
  add new cases there, so that a rename stays one command. It rebuilds the files it changes from
  `scripts/brand-originals`, so an edit to one of those files goes into the original too.
- The look is neutral glass. Fills are washes of white or black; colour only carries meaning, unless the user
  picks one of the themes of `kit::theme`. New interface uses `crates/kit`, whose README documents it.
- How things look is chosen once for the whole suite (`kit::style`, `kit::LookPanel`). No app has a look setting of its
  own. In the file manager, `suite_style.rs` puts that choice over its inherited settings and keeps off what was retired.
- Icons are Lucide, stroke width 1.75.
- A program that is not of Windows alone names `system`, never `rf_win`: `docs/systems.md`.
- Nothing waits on the interface thread: disk, shell and network work runs on a background executor.
- Do not run `cargo fmt`: the inherited code is not formatted with rustfmt.
- Automatic updates stay off (`LOCAL_FORK` in `crates/rf-app/src/installer.rs`): an update would put the
  original program in the place of ours. New versions of the suite come through the setup, when the user says so: `docs/updates.md`.

## Layout

| Path | Holds |
|---|---|
| `crates/kit` | Shared palette, window and controls, and the gallery |
| `crates/lang` | The languages: the texts of every app but the file manager, plurals, dates |
| `crates/system` | What a program asks of the system it runs on, Windows or Linux: `docs/systems.md` |
| `crates/suite` | What every app does besides its look: actions with a risk, background work, one instance, its window, the door for agents |
| `crates/xtask` | `cargo xtask new-app`, `doctor` and `check` |
| `crates/parts` | What is still to be built, one skeleton each. Not installed |
| `crates/creative` | Shared document engine, asset library, handoffs and editing engines for the eight Aversum Creative apps |
| `crates/apps` | Dock with launcher, quick settings and tiling; settings, task manager, administration, calculator, lock screen, notes, text editor, clock, calendar, camera, drawing, sending to nearby devices, downloads and torrents, video and music player, PDF reader, sound recorder, fonts, the server for agents, image viewer and editor, terminal, setup (Agorel Central), the browser (Rumo), and the eight creative apps (Skendor, Cromel, Glifora, Ondel, Kadrel, Plandra, Tablen, Ignera) |
| `reelioz` | Acervel Mídia: a program beside the suite, a fork under the GPL and a workspace of its own: `FORK_NOTES.md`. No code goes from it to the suite. What only one PC has stays in `reelioz/local`, out of git. Its About page names the original. Kept as source: neither Agorel Central nor a version of the suite brings it. A new library of it goes into `reelioz/LIBRARIES.txt` by `cargo xtask licences` |
| `vendor/rio` | The terminal's engine, a trimmed fork. `VENDORED.md` lists the changes and its tests |
| `vendor/dredgr-engine` | What reads the definitions of sources for the search of Downloads, a trimmed copy with no network of its own: `VENDORED.md` |
| `crates/rf-app` | The file manager's interface |
| `crates/rf-win` | Everything that talks to Windows |
| `crates/rf-core`, `crates/rf-archive` | File operations, archives |
| `crates/rf-ui` | Tokens, icons and low-level controls under the kit |
| `crates/rf-settings` | Settings, defaults and their file |
| `crates/rf-i18n`, `crates/rf-app/locales` | Interface languages |

Interface texts in the inherited code, the file manager, are Turkish keys inside `t!("...")`, with the English in
`crates/rf-app/src/i18n_en.rs` and other languages in `crates/rf-app/locales`.

## Build and test

```
cargo run --release -p kit --example gallery
cargo build --release -p rf-app -p rf-elevate -p rf-shellguard -p apps
cargo test --profile fast -p lang -p apps -p kit -p suite -p parts -p rf-ui -p rf-i18n
cargo run --profile fast -p parts -- --list
scripts/try-app.ps1 -Exe target\fast\calculator.exe -Out shot.png -Do list
```

`cargo xtask doctor` tells what the PC lacks to build. `cargo xtask check` looks at the packages the suite is made of and at
the licences that go with it (`cargo xtask licences`), and
`pack-suite.ps1` writes no installer when it fails. `crates/apps/commands.txt` holds what agents may ask of each app: changing a level
there needs the user's approval. Agents come in through `agent.exe`, an MCP server, and each app decides in `suite::door` by the
switches of the settings. A new or updated package fails `cargo vet` until it was read: `cargo vet certify` says so, never to make it pass.

Test and try changes with `--profile fast`: incremental, without the whole-program optimisation that makes `rf-app` take
10 minutes or more. Keep `--release` for programs that get installed and for speed measurements. Build only the packages that changed.

`cargo xtask new-app agenda "Agenda" calendar-days` begins a program and puts it in every list, such as `crates/apps/programs.txt`. `scripts/try-app.ps1` presses
the controls of a program by their id and photographs its window, with no mouse.

`scripts/install-suite.ps1 -Build target\release` copies the result to its folder. There, `setup.exe on` puts the
suite in the place of Windows' own apps and `setup.exe off` takes it back. With no argument `setup.exe` opens the window of the programs
(open, install, remove, update), or on a PC without the suite the installer: which
programs, which of them replace Windows' own, and which apps of Windows are removed (`setup/catalog.rs` lists both; a new program needs
a line there). `scripts/pack-suite.ps1` writes the installer with everything in one file, and `scripts/release-suite.ps1` a version that
installed suites update from. Try it only with `SETUP_SANDBOX` set to an
empty folder: programs, Start menu and registry go to places of the test, and nothing of Windows is removed.

`.cargo/config.toml` fetches git dependencies with the git CLI. Without git installed, set
`CARGO_NET_GIT_FETCH_WITH_CLI=false`.

This program moves and deletes real files. Try it on folders made for the test, with
`SUITEFILES_CONFIG_DIR` set to an empty folder and `SUITEFILES_MULTI_INSTANCE=1`. A test never changes the
Windows shell, ends `explorer.exe` or asks for administrator rights.
