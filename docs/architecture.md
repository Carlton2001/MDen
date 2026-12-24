# Architecture

MDen is a native Markdown reader and editor written in Rust with Zed's GPUI, for Windows 11 and native Wayland on Linux. GPUI draws the whole interface with the renderer selected by `gpui_platform` (Direct3D 11 on Windows, `gpui_wgpu` on Linux); there is no WebView.

## Workspace

```text
mden/
├── Cargo.toml            # Workspace manifest, shared dependencies, release profile
├── AGENTS.md             # Repository conventions and verification commands
├── docs/                 # Behaviour reference (this folder)
├── locales/              # Fluent catalogs (fr.ftl, en.ftl)
├── packaging/            # Linux and Windows packaging metadata
├── licenses/             # Generated notices of the Rust dependencies
├── perf/                 # Performance fixture and baseline
├── scripts/              # headless.sh (headless Mutter), headless.ps1 (separate Win32 desktop), perf.ps1, licence notices
├── assets/
│   ├── fonts/            # Inter, JetBrains Mono, New Computer Modern Math and their licences
│   ├── icons/            # lucide/ command icons, mden/ logo variants
│   ├── math/             # MiTeX Typst definitions and their licence
│   └── themes/           # dark.toml, light.toml
└── crates/
    ├── mden-core/        # Rope document, undo, Markdown block index, outline, change comparison, search
    ├── mden-fonts/       # Bundled fonts, embedded once for the interface, the exporters and formulas
    ├── mden-math/        # LaTeX formulas: MiTeX conversion, optional Typst typesetting to SVG
    ├── mden-syntax/      # Grammar lookup and release, highlighting by category, grammar notices; shared with Oxyde
    ├── mden-export/      # Standalone HTML exporter and optional Typst PDF generator
    ├── mden-ui/          # GPUI views, editors, workspace, spell checking, desktop accent
    └── mden-app/         # Entry point, CLI, single-instance IPC, file watcher, Wayland activation
```

Dependencies form a strict DAG:

* `mden-core`, `mden-fonts`, `mden-syntax`: no workspace dependency.
* `mden-math` → `mden-fonts`
* `mden-export` → `mden-core`, `mden-fonts`, `mden-math`
* `mden-ui` → `mden-core`, `mden-export`, `mden-fonts`, `mden-math`, `mden-syntax`
* `mden-app` → `mden-ui`, `mden-core`, `mden-export`, `mden-syntax`

Add a crate when a responsibility is self-contained and shared by several crates, as `mden-math` is by the reader and the exporters, and update this page. `mden-syntax` is shared with Oxyde, which builds a copy of its folder: its `Cargo.toml` inherits nothing from the workspace, and it makes no system call. `mden-app` hands the pages of released grammars back to glibc. Platform integration lives in target-gated modules of `mden-app`, with dependencies under `[target.'cfg(...)'.dependencies]`; the desktop accent and the spell checker stay in target-gated modules of `mden-ui`, which uses them directly.

## Features

`mden-app` enables `math` and `pdf-export` by default (`pdf-export` implies `math`). `--no-default-features` builds the lightweight HTML-only application, where formulas show their source.

## Main dependencies

| Responsibility | Crates |
| :--- | :--- |
| UI, text shaping, windowing, file dialogs | `gpui`, `gpui_platform` (Git, pinned to Zed `v1.31.0`, `default-features = false`, `wayland` on Linux) |
| Text buffer | `ropey` |
| Markdown | `pulldown-cmark` with exact source offsets |
| Highlighting | `syntect` with the Oniguruma regex engine, `two-face` (in `mden-syntax`) |
| Spell checking | Enchant 2 loaded at run time (`libloading`), Windows spell checking API (`windows`), `whatlang` |
| File watching | `notify` |
| Single instance | Unix socket and Wayland protocols on Linux, named pipe through `windows-sys` on Windows |
| Formulas | `mitex`, `typst`, `typst-svg` (feature `typeset` of `mden-math`) |
| PDF | `typst` (feature `pdf-export`) |

Validate a GPUI update on Windows 11 and native Wayland before moving the pinned revision. `mden-app` boots through `gpui_platform::application()`.

Oniguruma, a C library compiled and linked statically by `onig_sys`, has been archived upstream since April 2025 and receives no more fixes. MDen only runs the bundled grammars' regular expressions with it, on the document text. Compared with `fancy-regex`, it uses 7 to 15 times less memory per language and colours a language's first block about 10 times faster. If a vulnerability affects this use, switch back to `fancy-regex` by replacing the `regex-onig` feature of `syntect` with `regex-fancy` and the `syntect-onig` feature of `two-face` with `syntect-fancy` in `crates/mden-syntax/Cargo.toml`: both engines produce the same colours for the bundled grammars, but two-face then leaves out PowerShell, and TypeScript compiles to about 70 MiB of automata. Tree-sitter was measured as an alternative: it uses about as much memory and time, but adds about 0.8 MB to the binary per language.

## Core model (`mden-core`)

`mden-core` has no dependency on GPUI or windowing APIs, so parsing, editing and undo are tested headlessly with `cargo test -p mden-core`.

* **Document.** A `ropey::Rope` with its path, dirty flag, detected line ending and leading byte order mark (both preserved on save, the mark being left out of the text) and undo stack. Every mutation goes through `Document::apply_edit(byte_range, replacement)` or its variants, which records the inverse in the undo stack (coalescing typing within 400 ms), updates the rope, refreshes the AST and records the change as `Document::last_change`, also updated by undo, redo and retraction, so views shift their marks without comparing texts.
* **DocumentAst.** Top-level `BlockNode`s with a stable `BlockId`, a `BlockKind` (heading, paragraph, code block, list, table, block quote, callout with its kind, thematic break, page break, HTML block, footnote), exact byte and line ranges and a content hash; plus the outline, front matter, `<details>` disclosures, link reference labels, footnotes and named anchors.
* **Parsing.** After each transaction, only the blocks around the edit are reparsed: from the last block before the edit that follows a blank line to the first block after it that follows a blank line and starts at the same place with the same kind. The whole document is reparsed when the region changes a link reference definition, duplicates one defined elsewhere, changes a footnote definition label, could expand references beyond 50 KB, or when the edit touches front matter. Front matter is recognized only at the start of the document. Event ranges are stored relative to their block, so that the blocks after an edit move without touching their events; `BlockNode::events` returns them with their document ranges. When the edit leaves the headings, named anchors, footnotes and disclosure markers of the reparsed blocks unchanged, the indexes only update their positions instead of being rebuilt. Blocks are matched with the previous revision by content, position and edit range, so repeated identical blocks keep distinct identities. A changed link reference re-renders the distant blocks that use it. `parse_edit` measures the median and p95 of the parse and reindex (see [Performance](#performance)).
* **Search.** `SearchQuery::compile` builds a `Search` that finds the non-overlapping matches of a literal text or regular expression in the source and expands replacements. `Search::replace_all` returns one edit spanning every match, so that Replace All is undone in one step.
* **Changes.** `DocumentChanges::compare` diffs two ASTs block by block for the reload marks (see [system.md](system.md)).

## Performance

The goal is to be as fast and light as possible, without arbitrary absolute targets. `scripts/perf.ps1` measures the release build on Windows and compares each measure with `perf/baseline.toml`, recorded on the development machine. A duration worse than its baseline by more than 10%, or a size by more than 5%, is a regression to fix or justify; the script then exits with an error, as it does for a latency over its absolute limit. `scripts/perf.ps1 -Update` records the current measures as the new baseline, after an improvement or a justified regression.

* **Binary size**, stripped, with default features (`binary_mb`) and with `--no-default-features` (`binary_light_mb`).
* **Parsing**: median of the parse and reindex after an edit, measured by the `parse_edit` benchmark of `mden-core` (`parse_edit_ms`).
* **Startup**: median time from process creation to the end of the first frame showing the document (`startup_5000_ms`, `startup_50000_ms`), over 20 launches after a warm-up launch.
* **Memory**: median peak working set one second after that frame (`memory_5000_mb`, `memory_50000_mb`).
* **Typing**: median time to process a keystroke typed in Source and present the frame showing it (`typing_5000_ms`, `typing_50000_ms`).
* **Scrolling**: median time to process a scroll step in the Reader and present the frame (`scroll_50000_ms`).

The measures use 5,000-line and 50,000-line files built from `perf/fixture.md` (prose, lists, a table, code blocks and a local image) in `target/perf`. The script launches MDen on a separate desktop through `scripts/headless.ps1`, without the session or the single instance; each mode prints its measures and exits:

* `mden --perf <file.md>` opens the file in the Reader. Durations use the median of 20 launches because their p95 varies by up to 25% from one run to the next.
* `mden --perf-typing <file.md>` switches to Source, moves the cursor to line 1251, in a table of the fixtures, and types 100 characters 100 ms apart, after 10 unmeasured ones.
* `mden --perf-scroll <file.md>` scrolls the Reader by 40 pixels per frame for 300 frames, after 10 unmeasured ones.

Typing and scrolling dispatch each input at the start of a frame and time it until that frame is presented: the measure covers MDen's work, not the system's input delivery nor the compositor's latency. Their p95 must stay under one frame at 120 Hz, beyond which the delay is perceptible; the script reports a p95 over this limit as an error, whatever the baseline:

* Typing: 8 ms (`typing_5000_p95_ms`, `typing_50000_p95_ms`).
* Scrolling: 8.33 ms, so that at least 95% of the frames fit a 120 Hz refresh (`scroll_50000_p95_ms`).

## Code conventions

See [AGENTS.md](../AGENTS.md) for repository conventions and verification commands.

* Library crates (`mden-core`, `mden-math`, `mden-export`, `mden-ui`) propagate errors instead of panicking. `expect` is acceptable only for invariants that cannot fail at run time, such as a static regex or writing to a `String`, with a message naming the invariant.
* Never import `gpui` in `mden-core`, `mden-math` or `mden-export`.
* Validate UTF-8 byte ranges with `Rope::get_byte_slice` before converting them to character offsets.
