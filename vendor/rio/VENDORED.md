# Rio's terminal engine 0.5.32, vendored with changes

This is the engine of [Rio](https://github.com/raphamorim/rio), tag `v0.5.32` (MIT, © 2022-present Raphael Amorim): the VT
state machine, the grid with its history, selection, search, images and the pseudoconsole. `crates/apps/src/bin/terminal`
draws it with the kit. Rio's own window, renderer, fonts and settings are not here.

It is a workspace of its own, left out of ours by `exclude` in the root `Cargo.toml`.

| Crate | Holds |
|---|---|
| `librio` | Sessions, key encoding and the picture of the screen that a frontend draws |
| `rio-vt` | The parser, the grid, search, selection and image protocols |
| `teletypewriter`, `corcovado` | The pseudoconsole and its event loop |
| `rio-graphics`, `rio-grapheme-width`, `rio-unicode` | Image values and Unicode tables |

## Changes

Each change in the code is marked with `Lioz:`.

- `librio`: the C interface (`capi.rs`, headers, static library) and the embedded symbols font it needed are gone.
- `librio`: `SurfaceDesc::env` adds variables to the program's environment on Windows.
- `librio`: `SurfaceDelegate::color` answers a program that asks for a colour (OSC 4, 10, 11 and 12). Such questions were
  dropped, so programs could not tell a light window from a dark one.
- `librio`: `Surface::search` numbers lines from the first one of the session and keeps the newest matches. With a full
  history the old numbers pointed at other lines as soon as more was written. `Surface::reveal` and `RenderState::first_line`
  use the same numbers.
- Manifests: the optional dependencies on Rio's renderer and window (`sugarloaf`, `rio-window`, `wgpu`) and the benchmarks
  are gone. `parking_lot` is used without its `nightly` and `hardware-lock-elision` features, which would have reached every
  program of the suite.

The engine still answers programs that ask for its name with `Rio`: they choose what to send by that name.

## Tests

```
cargo test --manifest-path vendor/rio/Cargo.toml -p rio-vt -p librio -p teletypewriter
```

## Move to a newer version

Copy the seven crates of the new tag here and make the changes above again.
