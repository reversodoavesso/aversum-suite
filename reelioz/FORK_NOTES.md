# What Reelioz changes in Reelix

Based on [Reelix](https://github.com/demonzoned/Reelix) at `606fa71` (0.8.7), by Mark Van Hare and contributors, under GPL-3.0-or-later. This
folder keeps that licence, and is a workspace of its own beside the MIT-licensed suite: nothing of the suite links to it. The crates of the original
keep their names, `reelix-*`, so that its new versions can be merged.

The source of the program that came with a version of the suite is in <https://github.com/reversodoavesso/lioz-suite>, folder `reelioz`, at the
tag of that version, with what it takes to build it. The licences of its libraries, and where the source of each is, are in `LIBRARIES.txt`.

## Changed

- **A native window in the place of the web page.** `crates/reelioz` draws everything with the Lioz Kit, on GPUI and Direct3D 11. The web page of the original,
  `crates/reelix-web`, is kept for reference and is not built.
- **The server runs inside the program, with no network port.** `reelix_server::server::run_embedded` hands over the router and the window calls it in memory.
  `--server-url <url>` uses a Reelix server elsewhere.
- **Self-update is off** (`SELF_UPDATE` in `reelix-server/src/maintenance/updates.rs`): the releases of the original would take the place of this program.
- `sqlx` 0.9 with a newer SQLite, and other packages with known flaws brought up to date. `deny.toml` says why the rest is accepted.
- An approved request turns on the monitoring of a title that was already there, and its status follows the library within seconds.
- The program answers yt-dlp as its JavaScript engine (`reelix-direct/src/js.rs`), and starts every helper with no console window.
- To people and to the programs it talks to, it is called Reelioz.

## The window

| File of `crates/reelioz/src` | Holds |
|---|---|
| `pages.rs`, `people.rs`, `custom.rs`, `manual.rs` | What each page shows |
| `forms.rs`, `form.rs` | The forms |
| `view.rs` | All the drawing |
| `api.rs`, `server.rs`, `session.rs` | The way to the server, the server inside, and who is signed in |
| `whole.rs` | Tests of it all together, in a temporary folder |

Its texts and comments are in Portuguese, and it is not translated yet. The data is in `%LOCALAPPDATA%\Reelioz\data`, or where `--data-dir` says.

`crates/kit` and `crates/rf-ui` are copies of those of the suite, taken on 2026-12-26, with a licence file of their own (MIT). To bring them up to date, copy both together and
compare the versions of `gpui` and the `[patch.crates-io]` in `Cargo.toml`. The look chosen in the suite is also that of Reelioz.

## Build

The App Center of the suite brings it, updates it and takes it away: `docs/updates.md` of the suite. What it brings is the program and its licences, with no
helper and no definition of a site. FFmpeg, ffprobe and yt-dlp work when their files are beside the program, on the `PATH`, or named in its settings.
The App Center does not touch them, nor the folder `definitions`.

`build-local.ps1` audits the packages and builds into `dist`, and `install-local.ps1` installs that on this PC. What only one PC has goes in `local`, which is not in the
repository: `local/tools` (FFmpeg, ffprobe, yt-dlp and their licences) and `local/definitions` (Cardigann definitions of the sites its owner chose). Without
them it is built all the same. `cargo xtask licences`, in the suite, writes `LIBRARIES.txt` again after a package changed.

## Not tried yet

- Real download clients and media servers: qBittorrent, Jellyfin and others.
- Any indexer but the Internet Archive.
