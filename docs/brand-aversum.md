# Aversum — brand

## Name

**Aversum**  
Pronunciation: **a-VER-sum** (PT) / **uh-VER-sum** (EN).

Constructed from **aversus** (Latin: *turned away, reverse, inside-out* — direct tie to *Reverso do Avesso*) + **-um** (Latin: *domain, space*). It expresses the suite as the inside workspace of the machine: neutral, crafted, and direct.

## Linguistic Construction (Two Layers)

Every product name in this branch passes through two layers before adoption:

1. **Etymological layer:** two grounded roots (Latin, Greek, or shared technical cognates) describing what the tool actually structures.
2. **PT/EN assimilation layer:** removes harsh consonant clusters and ambiguous digraphs (`ch`, `th`, `x`, `j`), keeping 2–3 fluid syllables that read and sound naturally in both Portuguese and English.

> Web uniqueness screening has been performed on the names below against mainstream software/apps. Formal trademark searches (INPI classes 9 and 42, WIPO, USPTO, EUIPO) remain pending, following the same rule as Anamund (`D-54`).

## Signature

- Suite: **Aversum**
- Institutional: **Aversum by Reverso do Avesso**
- UI & App Dev Kit: **Aversum Kit** (`crates/kit`, `crates/suite`, `crates/lang`)
- 3D Game Engine: **Gravora Engine** (*gravis* + *ora/obra* — external `wgpu` engine target)
- Creative Edition: **Aversum Creative**

Do not use **"Hub"** in product copy (aligned with `brand-ordarch.md`).

## Creative Suite Apps (`Aversum Creative`)

Each creative app combines a unique constructed name with a plain PT/EN descriptor so its purpose is understood immediately:

| App ID | Full Title | Pronunciation | Etymology | Domain | RDA DS Accent | Lucide Icon |
|---|---|---|---|---|---|---|
| `skendor` | **Skendor Studio** | `SKEN-dor` | *skene* (scene) + *ordo* (order) | 3D scene, world, camera, lighting & project orchestration | `primary` (cyan) | `layers` |
| `cromel` | **Cromel Surface** | `kro-MEL` | *chroma* (color) + *velum* (layer) | Photo, painting, PBR textures, materials & color grading | `lotus` | `palette` |
| `glifora` | **Glifora Vector** | `gli-FOR-a` | *glyphe* (carve) + *forma* (form) | Vector illustration, UI/HUD, icons & typography | `cobalt` | `pen-tool` |
| `ondel` | **Ondel Audio** | `on-DEL` | *onda* (wave) + *-el* | DAW, synthesis, SFX, mixing & soundtrack | `magma` | `music` |
| `kadrel` | **Kadrel Motion** | `ka-DREL` | *cadre* (frame) + *reel* | Video editing, cutscenes, VFX, animation & captions | `aurora` | `film` |
| `plandra` | **Plandra CAD** | `PLAN-dra` | *plan/planta* + *draft/esquadra* | Parametric 2D floorplans, interiors, roads & blockout | `cobalt` | `ruler` |
| `tablen` | **Tablen Codex** | `TA-blen` | *tabula* (table) + *orden* | Balancing spreadsheets, narrative, dialogue & scripts | `nebula` | `book-open` |
| `ignera` | **Ignera Muse** | `ig-NER-a` | *ignis* (spark) + *generare* | Local/MCP AI generation, moodboards & approval queue | `aurora` | `sparkles` |

## Base Suite Anchor Renames

| Upstream (`lioz-suite`) | Aversum Name | Binary / ID | Notes |
|---|---|---|---|
| `Lioz` | **Aversum** | `SUITE` const | Replaces provisional name in `crates/kit/src/files.rs` |
| `Lioz Central` | **Agorel Central** | `setup` | *agora* + *portal* — installer, updater & launcher |
| `Reelioz` | **Acervel Mídia** | `reelioz` (source only) | *acervo* + *velum* — separate GPL workspace, excluded from suite builds and Agorel Central |
| `Rumo` | **Rumo** | `browser` | Preserved (already matches PT/EN brevity rules) |
| `Lioz Arquivos` | **Aversum Files** / **Aversum Arquivos** | `suitefiles` | Inherits suite name via `scripts/brand.ps1` |
| System utilities | **Aversum `<Name>`** | unchanged | Dock, Terminal, Ajustes, Notas, Relógio, Calculadora, etc. |

## Visual Language & RDA Design System Alignment

The neutral glass desktop foundation stays shared (`crates/kit`). Creative apps map their domain badge and focused controls to the **6 official RDA DS accents** (never using membership/tier names as palettes):

- **`primary`** (cyan `#22d3ee` dark / `#0e7490` light) — `Skendor Studio`
- **`lotus`** (rose/fuchsia) — `Cromel Surface`
- **`cobalt`** (blue/indigo) — `Glifora Vector`, `Plandra CAD`
- **`magma`** (warm amber/red) — `Ondel Audio`
- **`aurora`** (teal) — `Kadrel Motion`, `Ignera Muse`
- **`nebula`** (violet) — `Tablen Codex`

Glass densities follow the RDA DS spec: `clear`, `regular` (default), and `frosted` (dense panels, menus, dialogs).

Typography: **Archivo** (display), **Inter** (body), **Fira Code** (mono/data).

## Voice & Iconography

- Direct, operational, zero marketing hype.
- **Zero emojis as UI icons.** Use only official Lucide SVGs from `crates/rf-ui/src/icons.rs`.
- User-generated text may naturally contain emojis.
- Portuguese (BR) is the source language for UI strings (`t!`, `tf!`, `tn!`, `m!`); code, comments, docs, and commits are in English.

## Technical Compatibility Identifiers

During migration, the following internal identifiers remain stable so scripts, upgrades, and existing data paths keep working cleanly:

- Crate names inside the workspace: `kit`, `suite`, `lang`, `apps`, `creative`
- File manager binary name: `suitefiles` / `suitefiles-elevated` / `suitefiles-shellguard`
- Environment variable override: `SUITE_DATA_DIR`
- Project manifest filename: `studio.json` (with `.aversum/` metadata directory for handoffs and approvals)
