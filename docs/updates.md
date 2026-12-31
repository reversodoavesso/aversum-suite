# New versions

The setup is also the window of the programs, "Agorel Central": it opens, installs and removes them, and brings new versions. The
wizard is what it shows on a PC without the suite, and for what takes the place of Windows.

## What a version is

The whole suite has one version, the one of `crates/apps/Cargo.toml`. A version is a folder with `list.json` (version, what is new, and
size and SHA-256 of each program), `list.sig` (its Ed25519 signature) and one `.zst` file for each program. Any place that serves files by
name can hold it: a folder of the PC, a web server, the files of a GitHub release.

## How it is brought in

| Step | What holds |
|---|---|
| Look | The window asks when it opens. The dock asks once a day and only shows a notice, which can be turned off. Every open app also reads the cached status and triggers a throttled silent check when stale, showing a compact update indicator with a link to the GitHub release. Nothing is installed by itself unless the user turns on automatic updates in Agorel Central |
| Check | `list.sig` has to be of the key in `crates/apps/release.txt`, wherever the list is. An installer carries the same signature. A build with no key takes a list only from a folder inside the user's own, which other accounts do not write to |
| Compare | By the numbers of the version, never back to an older one. Only programs that are installed and differ are brought |
| Bring | Everything comes to `incoming` first and is held to its SHA-256. Until then the user can stop and nothing has changed |
| Change | The files change places together, `setup.exe` last. If one cannot, the others go back. A PC that goes off in between is put right by the next work |
| End | The new `setup.exe settle` writes its languages, shortcuts and kinds of file. Until it did, a file `unsettled` stays, and the window ends the work when it opens again |

A program that runs goes on with its old file until it closes; the window tells which. Only one window works at a time.

An installer that opens on a PC with the suite is a version too: it offers itself. In "Atualizações" the user can point to another folder,
a GitHub repository/release link, or an installer, and can turn on automatic background updates. `scripts/release-suite.ps1` refuses to write
an unsigned release when `crates/apps/release.txt` has a public key, clears stale files from `dist/release`, and verifies that `list.json` and
`list.sig` are present before returning.

## Making one

Raise the version in `crates/apps/Cargo.toml` and push it. Actions > Release build builds that commit on a clean machine of GitHub's, which never
sees the key. Download its programs, check them against `SHA256SUMS`, and pack them with `-Build <their folder>`. Or build on this PC with the first line:

```
scripts/build-release.ps1
scripts/release-suite.ps1 -Notes notes.txt -Key D:\keys\suite.txt
gh release create v0.2.2 (Get-ChildItem dist\release).FullName --title "Aversum 0.2.2" --notes-file notes.txt
```

The first builds in `target/publish`, with no path of this PC left in the programs. The second writes `dist/release`, with `Setup.exe` for new PCs,
and publishes nothing. The third publishes every file of the folder, which must be empty of an older version: installed suites look at the files
of the newest release that is not marked as a trial.

### Faster hotfix releases

When only specific apps changed (no edits to shared crates such as `kit`, `suite`, `lang`, `rf-ui`, `rf-win` or `system`), rebuild just those
targets plus `setup.exe`:

```
scripts/build-release.ps1 -Only notes,browser
scripts/build-release.ps1 -Only rf-app
```

`scripts/release-suite.ps1` automatically preserves the previous `dist/release` manifest and `.exe.zst` files in `dist/.release-cache` (or pass
`-Reuse <dir>`) and copies unchanged `.exe.zst` files by SHA-256 instead of recompressing them.

For lightweight hotfix releases on GitHub (once installed suites are on a version that supports `Entry.url`, i.e. `v0.2.6+`), pass `-BaseTag`:

```
scripts/release-suite.ps1 -Notes notes.txt -Key D:\keys\suite.txt -BaseTag v0.2.6
```

That skips `Setup.exe` (unless `-WithInstaller` is passed), packs only `setup.exe.zst` and the changed binaries, links unchanged entries to
their HTTPS URLs on the base release (chaining cleanly across consecutive hotfixes), still runs `cargo xtask check`, and signs the full
`list.json` with `list.sig`.

Windows examines a program it does not know when it first runs, for about 3 s each, one at a time. So the setup has them examined in the
background after it brought them, and the dock when it starts (`setup.exe ready`, `system::ready`): the first opening then takes 0.1 s.

`cargo xtask licences` writes `crates/apps/libraries.txt`, the licences of the libraries, which is installed with the programs. `cargo xtask check`
fails when it does not fit `Cargo.lock`.

`setup.exe key D:\keys\suite.txt` makes the key, once. The secret half stays out of the repository, with a copy somewhere safe: suites that
trust it take nothing signed by another. The public half and the address, the releases of
`reversodoavesso/aversum-suite`, are in `crates/apps/release.txt`.

## Trying it

`SETUP_SANDBOX` set to an empty folder keeps programs, Start menu and registry apart. A folder for `updates.json` in `SUITE_DATA_DIR`,
`{"from": "C:\\Users\\name\\versions"}`, says where to look.

### Recovery and validation

After staging and before the first rename, the setup writes and syncs a list of built names, prior existence and a backup timestamp to `incoming/pending.json`. Removing that file commits the swap. While it exists, recovery walks entries in reverse, moves installed candidates back to staging and restores previous files. The catalog determines destination paths. A locked file leaves the pending record and backups for a later retry. Do not clear the staging folder to resolve a failed rollback.

On Windows x86-64 on 2026-12-30, local changes over `b7c28fe`, 20 setup tests passed in isolation (`SETUP_SANDBOX` + `SUITE_DATA_DIR`, 1 ignored) with `cargo test --profile fast -p apps --bin setup -- --test-threads=1` (repeated successfully after the roadmap batch updates, 8.56s standalone / 3.01s in the full sweep). Coverage included fresh installation from fixtures, reuse of compressed assets and delta links, cancellation, damaged input, file replacement failures, isolated registry and Start menu changes. An interruption test reconstructed a partial swap and held a file open during recovery, then confirmed that a second recovery restored the full set. This simulates process interruption. Physical power loss was not tested.

The separate opt-in test used the local `target/release` build (setup 0.2.3, calculator and viewer 0.2.0) and the signed `dist/release` shelf (0.2.6). It installed those programs in a temporary folder, cancelled the first update, verified the old files, retried, then verified the new hashes and that no further update was offered. It does not execute those old binaries. To repeat, use fresh empty directories for `SETUP_SANDBOX` and `SUITE_DATA_DIR`, set `TEST_PREVIOUS_BUILD` and `TEST_SIGNED_RELEASE` to the respective absolute paths, and run `cargo test --profile fast -p apps --bin setup upgrade_from_local_build_to_signed_release -- --ignored --nocapture`.

`Get-AuthenticodeSignature` reported `NotSigned` for `dist/Setup.exe`, `target/release/setup.exe` and `target/publish/release/setup.exe`. The signed update list authenticates the release to the suite. Windows publisher trust still requires a signing identity and a signed candidate.

**Mapped free option (for later evaluation):** [SignPath Foundation](https://signpath.org) provides free Windows Authenticode code signing for OSI-licensed open-source projects via GitHub Actions and accepts maintainers in Brazil (subject to application approval and public open-source compliance). Microsoft Azure Artifact Signing Public Trust does not currently support Brazil; **Certum Open Source (SimplySign cloud)** (~€49/year) is a low-cost fallback if needed.
