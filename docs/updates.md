# New versions

The setup is also the window of the programs, "Central de aplicativos": it opens, installs and removes them, and brings new versions. The
wizard is what it shows on a PC without the suite, and for what takes the place of Windows.

## What a version is

The whole suite has one version, the one of `crates/apps/Cargo.toml`. A version is a folder with `list.json` (version, what is new, and
size and SHA-256 of each program), `list.sig` (its Ed25519 signature) and one `.zst` file for each program. Any place that serves files by
name can hold it: a folder of the PC, a web server, the files of a GitHub release.

The list also has, apart, the programs beside the suite, each with a version of its own: Reelioz, under the GPL, with its licences and the address
of its source. The suites up to 0.2.1 pass over that part. The installer does not carry it.

## How it is brought in

| Step | What holds |
|---|---|
| Look | The window asks when it opens. The dock asks once a day and only shows a notice, which can be turned off. Nothing is installed by itself |
| Check | `list.sig` has to be of the key in `crates/apps/release.txt`, wherever the list is. An installer carries the same signature. A build with no key takes a list only from a folder inside the user's own, which other accounts do not write to |
| Compare | By the numbers of the version, never back to an older one. Only programs that are installed and differ are brought |
| Bring | Everything comes to `incoming` first and is held to its SHA-256. Until then the user can stop and nothing has changed |
| Change | The files change places together, `setup.exe` last. If one cannot, the others go back. A PC that goes off in between is put right by the next work |
| End | The new `setup.exe settle` writes its languages, shortcuts and kinds of file. Until it did, a file `unsettled` stays, and the window ends the work when it opens again |

A program that runs goes on with its old file until it closes; the window tells which. Only one window works at a time.

Reelioz comes only when the user presses its button, into `Programs\Reelioz`, and changes together with the suite once it is there. Only the files that
came are touched, as listed in `BESIDE` of `setup/catalog.rs`: what the user put in that folder stays, also when Reelioz or the suite is taken away.

An installer that opens on a PC with the suite is a version too: it offers itself. In "Atualizações" the user can point to another folder
or to an installer.

## Making one

Raise the version in `crates/apps/Cargo.toml` and push it. Actions > Release build builds that commit on two clean machines of GitHub's, which never
see the key: one makes the suite, the other Reelioz. Download both into one folder, check them against the two `SHA256SUMS` files, and pack them with
`-Build <that folder>`. The tag has to be of the commit that was built: it is where the source of Reelioz is said to be. Or build on this PC with the first line:

```
scripts/build-release.ps1
scripts/release-suite.ps1 -Notes notes.txt -Key D:\keys\suite.txt
gh release create v0.2.0 (Get-ChildItem dist\release).FullName --title "Lioz 0.2.0" --notes-file notes.txt
```

The first builds in `target/publish`, with no path of this PC left in the programs. The second writes `dist/release`, with `Setup.exe` for new PCs,
and publishes nothing. The third publishes every file of the folder, which must be empty of an older version: installed suites look at the files
of the newest release that is not marked as a trial.

Windows examines a program it does not know when it first runs, for about 3 s each, one at a time. So the setup has them examined in the
background after it brought them, and the dock when it starts (`setup.exe ready`, `system::ready`): the first opening then takes 0.1 s.

`cargo xtask licences` writes `crates/apps/libraries.txt`, the licences of the libraries, which is installed with the programs. `cargo xtask check`
fails when it does not fit `Cargo.lock`.

`setup.exe key D:\keys\suite.txt` makes the key, once. The secret half stays out of the repository, with a copy somewhere safe: suites that
trust it take nothing signed by another. The public half and the address, the releases of
`reversodoavesso/lioz-suite`, are in `crates/apps/release.txt`.

## Trying it

`SETUP_SANDBOX` set to an empty folder keeps programs, Start menu and registry apart. A folder for `updates.json` in `SUITE_DATA_DIR`,
`{"from": "C:\\Users\\name\\versions"}`, says where to look.
