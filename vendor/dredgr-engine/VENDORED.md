# dredgr's engine 1.4.7, vendored with changes

This is the crate `dredgr-engine` of [dredgr](https://github.com/OpusNano/dredgr), tag `v1.4.7` (MIT, © 2026 the dredgr contributors): it reads
definitions of sites in the Cardigann format, says which requests a search needs and reads the answers. It has no network, file or
process code. `crates/apps/src/bin/downloads` sends the requests, and decides which of them may be sent. dredgr's server, its interface
and its built-in sites are not here, and no definition of a site comes with it.

It is a workspace of its own, left out of ours by `exclude` in the root `Cargo.toml`.

## Changes

Each change in the code is marked with `Lioz:`.

- `term.rs` was written anew, and `newznab.rs` is gone: the originals follow rules read from the code of a program under the GPL. The
  suite has its own reader of feeds.
- `definition.rs`: keys that appear twice are found with a set, in a time that does not grow with the square of the file.
- `release.rs`: a magnet link made from an info hash has no trackers. The program adds those the user chose.
- `limits.rs` is new: how long a value, a request and a page may get, a clock for each answer of a site (30 s), and the work that the
  regular expressions of one definition may take to compile. `lib.rs` names it. Its tests cover the changes below.
- `regex.rs`: a pattern is refused when .NET has no such construct (`\g`, `\K`, `\R`, `(?P>`, `(?~`, unknown flags), when it is over 4 KB,
  50 groups or 20 backreferences, when a repeat is over 1000 or nested ones over 10,000, and when a backreference may read a group of a
  lookaround or one with a backreference of its own. The engine is built with limits of size, takes 200,000 steps instead of a million,
  and reads at most 64 KB when it has to backtrack. Replacing stops at 4 MB or 5 seconds, and every slice is checked.
- `regex/simple.rs`: a pattern of more than 64 steps goes to the engine.
- `filter.rs`: a value over 4 MB is an error, seen while it is built; `validate` and `htmldecode` no longer take the square of its length;
  messages are cut.
- `template.rs`: a text over 4 MB is an error, seen while it is built, and so is printing a list, which was a panic.
- `definition.rs`: at most 512 KB, 64 search paths, 500 fields and 200 diagnostics, whose paths and messages are cut.
- `search.rs`, `search/download.rs`: requests, rows, appended fields, releases and pages have a size, and each answer its time;
  `magnet:` is looked for without cutting a character in two.
- `login.rs`: requests have a size and at most 1000 fields; `login.cookies` are read in one pass.
- `css.rs`, `json.rs`: a selector has at most 8 KB, and 64 steps in CSS, and stops matching when the time is over. An answer in JSON has at
  most 4 million values and 50,000 names in one object, and its text stops at 4 MB.
- `release.rs`: at most 200 pieces of a genre are read, and peers are added without overflow.
- `date.rs`: amounts and timestamps past the calendar are errors, and long runs of digits do not overflow.
- `html/tree.rs`, `html/tokenizer.rs`, `html/mod.rs`, `html/xml.rs`: a page has at most 4 million nodes and attributes, 20,000 open elements,
  512 formatting elements to repeat and 1000 attributes in a tag; past them the rest of a page in HTML is not read, and one in XML is an
  error. Templates and their hosts are found without going through all of them.
- Tests: the few definitions they read are in `tests/data`. Those that need files from elsewhere or Python are gone, with the
  html5lib suites.
- `Cargo.toml`: the versions that came from dredgr's workspace are written out.

## Tests

```
cargo test --manifest-path vendor/dredgr-engine/Cargo.toml --target-dir target/dredgr
```

## Move to a newer version

Copy `crates/dredgr-engine/{src,tests}`, `LICENSE` and `NOTICE` of the new tag over these, without `newznab.rs`, and make the changes above
again: `git diff` shows them. Read what is new in it for network, file and process code before it goes into a program.
