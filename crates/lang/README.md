# lang

The languages of the suite. A text is written in Portuguese where it is used, and that text is also its key in `words/<code>.json`, one
file for each language. An app needs nothing to be set: `kit` chooses the language at the start, the one Windows shows itself in or
the one the user chose in the settings for the whole suite, and follows a change while the app runs.

| In the code | For |
|---|---|
| `t!("Abrir")` | A text. `&'static str` |
| `tf!("{name} está pronto")` | A text with holes, as in `format!`. A translation may put them in another order |
| `tn!(n, "1 arquivo", "{} arquivos", n)` | A count. The last text is the key, and the files hold a form for each plural of the language |
| `m!("Calculadora")` | A text in a constant. It only marks it: show it with `lang::say(NAME)` |

`#[macro_use] extern crate lang;` at the top of a program brings them in.

- Dates, hours, the names of days and months and the decimal mark come from Windows, through `lang::dates`. Do not write them by hand.
- Texts for agents and logs, names of commands and values that are saved are not translated. A saved value in the user's language would be lost
  when the language changes: folders of the user's own files go through `apps::own_folder`.
- Do not put a sentence together from pieces. Languages order them differently.

## Add or change a text

Write it in Portuguese with one of the macros, then:

```
WORDS_OUT=some/folder cargo test --profile fast -p lang --test words
```

writes to `some/folder/<code>.jsonl` what each language lacks. Add the translations to `words/<code>.json`. Without `WORDS_OUT` the same
test fails while a text is missing, is no longer used, or has other holes or other plural forms than it should. What a file lacks is shown in English.

## Add a language

Put `words/<code>.json` there, with every text. Its name is the shortest tag that tells it apart: `de`, `pt-PT`, `zh-Hant`. `nearest` in `src/lib.rs` maps the
tags of Windows to the files, `src/plural.rs` has the plural rules and `is_rtl` the languages written from right to left, for which
every window is mirrored. The settings, the setup and `install-suite.ps1` find the file by themselves.

Text of more than one line goes in `kit::prose`: the text engine puts the lines of a right-to-left paragraph in the wrong order. A Latin
name at the start of such a text is marked by `lang` itself.

There are 86 languages: those Windows 11 is offered in, but for Cherokee. The translations other than Portuguese were made by a
language model and were not reviewed by native speakers. The least sure are Uyghur, Konkani, Quechua, Māori, Scottish Gaelic, Amharic,
Maltese, Luxembourgish, Tatar, Lao, Odia, Assamese and Malayalam: read them first.
