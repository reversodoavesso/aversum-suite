# Contributing

Thanks for wanting to help. [AGENTS.md](AGENTS.md) has the rules of the code, where things are and how to build and test. They are the same for
people and for AI tools. Security problems go to [SECURITY.md](SECURITY.md), not to a public issue.

- **One change per pull request**, with what was wrong and how you tried it. A picture helps for anything visible. Say what you could not try.
- **Try file operations on folders made for the test**, with `SUITEFILES_CONFIG_DIR` set to an empty folder and `SUITEFILES_MULTI_INSTANCE=1`, and
  the setup only with `SETUP_SANDBOX` set to an empty folder.
- **Add a test** for logic that can break. `cargo test --profile fast -p lang -p apps -p kit -p suite -p parts -p rf-ui -p rf-i18n` has to pass.
- **A missing control goes into the kit first** ([crates/kit](crates/kit/README.md)), and then into the app.
- **Do not run `cargo fmt`**: the inherited code is not formatted with it.

## Languages

The texts are written in Brazilian Portuguese in the code and translated in `crates/lang/words`, one file for each language
([crates/lang](crates/lang/README.md)). Most translations were not read by a native speaker, so a correction to a single line is a good first
pull request.

What you contribute is under the [MIT license](LICENSE) of the project.
