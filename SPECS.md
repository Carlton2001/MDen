# SPECS.md — Mden (Native Markdown Reader & Editor)

## 1. Vision & Non-Negotiable Constraints

**Mden** is a lightweight, native Markdown reader and editor built in **Rust** using Zed's **GPUI**, targeting **Windows 11** and **native Wayland on Linux**. It pairs a distraction-free editing surface with a spacious window title bar that is easy to grab.

### Hard Engineering Targets
* **Zero WebView / Electron.** GPUI draws the application UI using the native renderer selected by `gpui_platform`. Upstream currently uses Direct3D 11 on Windows and `gpui_wgpu` on Linux.
* **Cold start.** `< 50 ms` at p95 from a fresh process launch to the first presented frame showing the requested document from the standard corpus.
* **Memory footprint.** Peak resident memory from document open through scrolling must stay below `40 MB` for the standard corpus (`< 5,000` lines per file) and `80 MB` for the large-file corpus (representative `50,000+` line files). Measure RSS on Linux and process working set on Windows.
* **Scrolling.** Deliver an updated frame on at least 95% of refreshes during a repeatable active scroll on a `120 Hz` display.
* **Typing latency.** `< 8 ms` at p95 from delivery of the input event to submission of the first frame showing the edit.
* **Binary size.** The stripped lightweight release binary built with `--no-default-features` must be `< 25 MB` (`lto = "thin"`, `codegen-units = 1`, `strip = true`). The application enables `math` and `pdf-export` by default. Measure its release size separately.
* **Headless Testability:** `mden-core` must have **zero dependency** on `gpui` or OS windowing APIs so all parsing, AST mapping, rope editing, search, and undo/redo logic can be tested via `cargo test -p mden-core` without a display server.

Run the performance benchmarks in release mode with default features, one window, and one open document at a time. Use fixed Markdown fixtures covering prose, tables, code, and local images. Record the CPU, GPU, OS, compositor on Linux, display refresh rate, and filesystem cache conditions for the reference run on each platform.

---

## 2. Cargo Workspace Architecture

```text
mden/
├── Cargo.toml                  # Workspace manifest, shared dependencies, release profile
├── SPECS.md                    # This specification
├── assets/
│   ├── fonts/                  # Embedded application fonts and their licenses
│   ├── icons/                  # SVG vector icons (UI chrome, callouts, app icon)
│   ├── math/                   # MiTeX Typst definitions for converted formulas, and their license
│   ├── syntaxes/               # Precompiled extra grammars and their licenses
│   └── themes/                 # Built-in TOML themes (dark.toml, light.toml, sepia.toml)
└── crates/
    ├── mden-core/              # Pure Rust: Rope buffer, Markdown AST, search, outline, undo/redo
    ├── mden-ui/                # GPUI views, virtualized Markdown blocks, Visual Editing, keybindings
    ├── mden-math/              # LaTeX formulas: MiTeX conversion, optional Typst typesetting to SVG
    ├── mden-export/            # HTML standalone exporter & optional Typst PDF generator
    └── mden-app/               # Entry point, CLI args, single-instance IPC, OS file watcher, windowing
```

### Dependency Direction (Strict DAG)
* `mden-core` $\rightarrow$ *(no internal workspace dependencies)*
* `mden-math` $\rightarrow$ *(no internal workspace dependencies)*
* `mden-export` $\rightarrow$ `mden-core`, `mden-math`
* `mden-ui` $\rightarrow$ `mden-core`, `mden-export`, `mden-math`
* `mden-app` $\rightarrow$ `mden-ui`, `mden-core`, `mden-export`

### Recommended Crates

| Responsibility | Crate | Notes |
| :--- | :--- | :--- |
| **GPU UI, Text Shaping & Windowing** | `gpui`, `gpui_platform` | Use Git dependencies from the [upstream Zed repository](https://github.com/zed-industries/zed) with `default-features = false` on both. Enable the `wayland` feature of `gpui_platform` in the Linux target dependencies. |
| **Text Buffer** | `ropey` | $O(\log N)$ edits, UTF-8 byte/char/line conversions. |
| **Markdown Parser** | `pulldown-cmark` | Event-based CommonMark parser with exact source byte offsets (`into_offset_iter`) and extensions as specified in §4. |
| **Code Highlighting** | `syntect` + `two-face` | Background highlighting of Markdown source and fenced code blocks with the Sublime grammars of syntect and bat, plus a precompiled PowerShell grammar. |
| **Search / Regex** | `regex` | Fast literal and regex search across the rope buffer. |
| **Spell Checking** | Enchant 2 (`libloading`), Windows spell checking API (`windows`), `whatlang` | Load `libenchant-2.so.2` at run time on Linux and create `ISpellCheckerFactory` through COM on Windows. Detect languages with `whatlang`. |
| **File Watching** | `notify` | `ReadDirectoryChangesW` (Windows) and `inotify` (Linux). |
| **Native File Dialogs** | GPUI path prompts | Use GPUI for open and save dialogs. Add `rfd` only if a required behavior, such as extension filtering, needs a separate dialog implementation. Enable its `xdg-portal` backend on Linux if used. |
| **Single-Instance IPC** | `interprocess` | Prefer its local socket API where it supports the endpoint and access rules in §6.1. Use target-specific IPC APIs within `mden-app` where needed. |
| **Configuration** | `serde`, `toml`, `dirs` | User config in `$XDG_CONFIG_HOME/mden/config.toml` or `%APPDATA%\mden\config.toml`. |
| **PDF Export** | `typst` (behind feature `pdf-export`) | Pure-Rust Markdown $\rightarrow$ Typst $\rightarrow$ PDF pipeline without headless browsers. |
| **Formulas** | `mitex`, `typst`, `typst-svg` (feature `typeset` of `mden-math`, enabled by the `math` feature of `mden-export` and `mden-app`, which `pdf-export` implies) | Convert LaTeX formulas to Typst with MiTeX and typeset them as SVG in `mden-math`, shared by Reader, HTML and PDF. Use the specification prebuilt in `mitex-spec-gen`. |

Declare `gpui` and `gpui_platform` as Git workspace dependencies pinned to the same `rev`. The workspace currently pins the commit tagged [Zed `v1.31.0`](https://github.com/zed-industries/zed/releases/tag/v1.31.0). Check the latest upstream commit for each release and validate updates on Windows 11 and native Wayland before pinning the new revision. `mden-app` boots through `gpui_platform::application()`, which selects the upstream backend for the host. See the [GPUI integration guide](https://github.com/zed-industries/zed/blob/main/crates/gpui/README.md).

Add a workspace crate when a responsibility is self-contained and shared by several crates, as `mden-math` is by the reader and the exporters, and update the tree and the dependency graph above. Place platform-specific system integration in target-gated modules within `mden-app`, with Cargo dependencies declared under the corresponding `[target.'cfg(...)'.dependencies]` sections. Consider extracting a shared platform crate when more than one workspace crate needs those services. The desktop accent and the spell checker stay in target-gated modules of `mden-ui`, which uses them directly.

---

## 3. Core Domain Model (`mden-core`)

### 3.1 Document & Rope Buffer
```rust
pub struct Document {
    pub id: DocumentId,
    pub path: Option<PathBuf>,
    pub rope: ropey::Rope,
    pub dirty: bool,
    pub line_ending: LineEnding, // Lf | CrLf (detected on load, preserved on save)
    pub history: UndoStack,
    pub ast: DocumentAst,
}
```
* **Edit Transactions:** Every mutation goes through `Document::apply_edit(byte_range: Range<usize>, replacement: &str)`:
  1. Records inverse delta into `UndoStack` (coalescing consecutive single-character typing within a `400 ms` window).
  2. Updates `rope`.
  3. Refreshes `DocumentAst` for the new document revision.
  4. Records the replaced range and the revisions it joins as `Document::last_change`, which undo, redo and retraction also update, so that views can shift their marks without comparing texts.

### 3.2 Markdown Parsing & Block Indexing
`DocumentAst` indexes top-level blocks by their exact byte and line ranges in the `Rope` for virtualized rendering and bidirectional scroll sync.

```rust
pub struct DocumentAst {
    pub blocks: Vec<BlockNode>,
    pub outline: Vec<OutlineItem>,
    pub frontmatter: Option<FrontmatterBlock>,
}

pub struct BlockNode {
    pub id: BlockId,               // Stable for blocks matched across revisions
    pub kind: BlockKind,           // Heading, Paragraph, CodeBlock, List, Table, BlockQuote, Callout, ThematicBreak, PageBreak, HtmlBlock
    pub byte_range: Range<usize>,  // Exact byte offsets in Document::rope
    pub line_range: Range<usize>,  // 0-indexed start..end lines
    pub content_hash: u64,         // Hash of the source slice used to match blocks
}
```
* **Parsing.** The initial implementation reparses the full document with `pulldown-cmark` after each edit transaction. Reconcile blocks with the previous revision using their source content, position, and edit range so repeated identical blocks retain distinct identities. Refresh the byte and line ranges for the new revision. Benchmark the full parse and block-index update on the standard corpus with a `< 1 ms` p95 target.
* **Rendering cache.** Reuse shaped text and highlighted spans for matched blocks when their parsed rendering inputs and layout settings still agree. A reference definition can change links or images in a distant block whose source hash is unchanged. Recompute that block's rendered content when the resolved reference changes. See the [CommonMark parsing strategy](https://spec.commonmark.org/0.31.2/#appendix-a-parsing-strategy).

### 3.3 Outline & Search
* **Outline:** Extracted directly from `Heading` blocks (`H1`–`H6`) with `title`, `level`, `byte_range`, and `line`.
* **Search.** Find literal or regular-expression matches with case sensitivity and whole-word options. Each match carries its source byte range and the ID of the rendered block where it starts, when one exists. Source-only matches such as reference definitions remain searchable.

---

## 4. Markdown & GFM Feature Specification

1. **CommonMark and GitHub Flavored Markdown.**
   * Support tables, task list items, strikethrough with one or two tildes, literal autolinks for URLs and email addresses, and `tagfilter` for disallowed raw HTML. These are the five [GFM extensions](https://github.github.com/gfm/). Preserve the source byte ranges for literal autolinks. Enable footnotes (`[^1]`) and GitHub alerts as additional features.
   * **Raw HTML.** HTML export applies GFM `tagfilter`, then sanitizes the resulting HTML. It retains safe elements such as HTML tables and definition lists. Reader (including Split), Visual Editing, and PDF interpret the supported HTML elements below and display remaining raw HTML as literal text. HTML comments are hidden in rendered views, apart from the page break marker which retains its designated behavior.
   * **Inline HTML.** Render `<br>` as a line break and format supported inline tags, including `<sub>`, `<sup>`, `<ins>`, and `<kbd>`. Resolve `[label](#name)` to an explicit `<a name="name"></a>` anchor or a generated heading anchor. Explicit anchors are available in link suggestions and do not appear in the outline.
   * **Images.** Render standalone `<img>` blocks, optionally wrapped in `<p align="center">` or `<p align="right">`, and `<picture>` with `<source>` variants for `prefers-color-scheme`. Resolve local paths relative to the document and allow HTTP(S) images in Reader, Visual Editing, and HTML export. Honor pixel and percentage widths within the reading column. Reader tries the selected theme image, then the fallback `<img>`, and displays `alt` text if loading fails. HTML export embeds readable local images, and PDF uses the local light variant or local fallback image. PDF maps raster pixels and explicit HTML pixel widths at 96 px per inch. Percentage widths use the available column. Respect left, center and right alignment and scale oversized images down proportionally to fit the printable area.
   * **Collapsible sections.** Render top-level `<details>` and `</details>` on their own lines as a collapsible section in Reader, Split, and Visual Editing. A single-line `<summary>…</summary>` immediately after the opening tag supplies its text label. Separate the body with blank lines as for other CommonMark HTML blocks. Render the body as Markdown, including nested sections. Sections start collapsed unless `<details open>` is present. Toggling a section does not edit the document. HTML export emits native collapsible sections, and PDF export includes the summaries and bodies in full.
   * **Lists:** In rendered views, put each bullet, number or checkbox in its own column so that wrapped lines and nested content align with the item's text. Separate items with a small vertical gap.
   * **Interactive Task Lists:** Display rounded checkboxes in place of list markers. Checked boxes use the accent color and a Lucide check mark. Clicking a rendered `- [ ]` / `- [x]` checkbox mutates the exact `[ ]` $\leftrightarrow$ `[x]` byte in `Document::rope` without disrupting cursor focus or scroll position.
   * **List continuation:** In Source (including the Code pane in Split) and Visual Editing, `Enter` on a list marker's line adds the next item at the same indentation. It increments ordered markers, repeats bullets, and starts tasks unchecked. On an empty item, `Enter` removes its marker. `Shift+Enter` inserts a plain line break.
   * **Markdown completion:** In Source (including the Code pane in Split) and Visual Editing, pair `**`, `~~`, single backticks, square brackets, and link destination parentheses as they are typed. Typing a generated closer advances over it. `Backspace` removes an empty pair. Continue typing asterisks, tildes, or backticks inside an empty pair to produce a literal run for thematic breaks and fences.
   * **Typed Markdown templates:** With completion enabled, press `Enter` at the end of an unclosed code fence's opening line to insert a matching closing fence and place the caret on the empty line between them. The opener can carry a language and use three or more backticks or tildes. Press `Enter` after `||` on its own line to insert the same three-column table as the command-palette template. Both insert `Column 1` through `Column 3` in the header and `Text` in the body cells, with `Column 1` selected for replacement. `Shift+Enter` inserts a plain line break.
   * **Suggestions:** In `[label](…)` suggest local paths relative to the document, or to the workspace folder for an untitled draft. Include indexed Markdown files from the workspace. In `![alt](…)` suggest images from the configured asset directory and allow browsing typed relative paths. Inside a link destination beginning with `#`, suggest headings in the current document. HTML export emits the same unique heading anchors. PDF links to heading anchors jump to the corresponding headings. In `[^…]` and `[label][…]` suggest existing footnote and link reference labels. Use `Ctrl+Space` to reopen suggestions, the arrow keys to select, `Tab` or a click to accept, and `Esc` to dismiss.
   * **Spell checking.** In Source (including the Code pane in Split) and the block being edited in Visual Editing, underline misspelt words with a wavy line in the danger color. Use the checker of the system: Enchant on Linux, which reads the installed Hunspell, Nuspell or Aspell dictionaries, and the Windows spell checking API with the languages installed in the system settings. Without either, the document stays unchecked. Check the text of paragraphs, headings, lists, tables, quotations and link labels, leaving out code, HTML blocks, text inside inline `<code>` and `<samp>` tags, front matter, link destinations and bare addresses, as well as words with digits, inner capitals or dots, single letters, paths and e-mail addresses. Check a word split by emphasis, strong, strikethrough, superscript, subscript or link marks, or by inline HTML styles such as `<b>`, such as `pré*fé*rence`, as displayed; its underline spans the marks inside it, and a suggestion replaces them with the plain word. Detect the language of each block with at least 40 letters. Shorter blocks use the language of the document, detected on its first 16 KiB of prose, then the dictionary of the system locale. A detected language with a dictionary is used even when the detection is unsure; a block or document reliably detected in a language without a dictionary stays unchecked. When the dictionary of a block with at least eight distinct words does not know half of them or more, check the block with the other installed dictionaries and keep the one knowing the most, provided it knows more than half; otherwise leave the block unchecked as written in a language without a dictionary. A short English sentence in a French document is thus checked in English, and an Italian paragraph without an Italian dictionary is not underlined, while shorter blocks, such as titles, keep their dictionary and their underlines, at the cost of leaving unmarked a longer block in which half the words are misspelt and of checking a short foreign sentence in the language of the document. Among the dictionaries of a language, prefer the region of the system locale, then the generic dictionary, then the main region of the language. Check in the background on a dedicated thread, at once on opening and 300 ms after the last edit, remembering the words already checked. Edits, including undo, redo, checking a task and removing an empty new block, keep the underlines outside the changed text, and the word being typed stays unmarked until the caret leaves it. Right-clicking a character of a misspelt word adds to the top of the editor menu **Add to Dictionary**, which writes to the personal dictionary shared with the other applications, and **Ignore**, which accepts the word until MDen exits. Up to six suggestions appear above them as soon as the checker returns them, without blocking the interface; the checker handles document checks in batches of 256 words so that suggestions do not wait for a whole document. Choosing a suggestion replaces the word as an undoable edit. In the same group, **Paragraph Language** shows the language the block under the pointer is checked in and opens, when hovered or clicked, a submenu with **Automatic Detection** and each detectable installed language, the current choice checked. Choosing a language checks the block in it instead of the detected one; **Automatic Detection** returns to detection. The entry appears when right-clicking anywhere in a checked block (not in code, nor with spell checking off), even without a misspelt word, so a language can be chosen before writing. The choice covers the whole top-level block (a list or a quotation as a whole), follows the edits of the block, including when it is split, and lasts until the tab closes or MDen exits; it is neither saved in the file nor in the session, and is lost if the document changes without the editor following it.
   * **Formulas.** Parse `$…$` as inline and `$$…$$` as display formulas with pulldown-cmark's math extension: a `$` followed by a space does not open a formula, and `\$` writes a literal dollar. Write formulas in LaTeX; MiTeX converts them to Typst, whose layout uses the embedded New Computer Modern Math font at 1.15 times the size of the surrounding text. In Reader, Split and Visual Editing, draw them as vector masks in the text color (the link color inside a link), so they stay sharp at any zoom and follow the theme; explicit LaTeX colors are ignored. Inline formulas reserve their width in the line with no-break spaces, sit on its baseline and never wrap; a tall inline formula may overlap the neighbouring lines. Display formulas are centred on their own line and scroll horizontally when wider than the column. A formula Typst cannot typeset shows its source in monospace in the danger color. Copying a selection that touches a formula copies its whole source with its dollars. In Visual Editing, clicking a display formula opens its block. HTML export embeds each formula as an SVG image in the text color with its source as `alt`, and invalid ones as `<code>`. PDF typesets formulas natively and shows invalid ones as raw source. Source colors formulas as a whole in the number color, and spell checking skips them. Without the `math` feature, formulas show their source in monospace without the error color.
   * **Footnotes.** Number references and definitions in encounter order in the rendered document. Repeated references share one number. Clicking a superscript reference navigates to its definition. HTML uses linked superscripts and PDF places notes at the foot of the page.
   * **Nested blocks.** Preserve heading levels, rules, table layout, code labels, copy controls and independent syntax highlighting inside lists, quotations and alerts.
   * **GFM Tables:** Use a shaded bold header, a fine grid and alternating row fills. Render with column alignment (`Left`, `Center`, `Right`). In Source or Visual Editing, pressing `Tab` / `Shift+Tab` inside a table advances cells and auto-pads pipe columns.
2. **Frontmatter:**
   * Detect leading `---` (YAML) or `+++` (TOML) blocks. Reader and the rendered pane in Split show a localized Metadata panel, initially collapsed. Expanding it reveals the original contents in monospace. Visual Editing keeps the contents visible for editing.
3. **Admonitions / Callouts:**
   * Parses GitHub/Obsidian blockquote syntax: `> [!NOTE]`, `> [!TIP]`, `> [!IMPORTANT]`, `> [!WARNING]`, `> [!CAUTION]` with a blue, green, purple, amber or red accent respectively. Reader, Split, Visual Editing, HTML and PDF share the same Lucide icons, title and rule colors and tinted backgrounds. The app uses separate dark colors and localized titles. Exports keep the English alert labels and light print colors.
   * Define common colors for quotes, tables, panels and alerts in `mden-export/src/presentation.rs`. Refresh both tracked demo exports from the repository root with `cargo run -p mden-export --features pdf-export --example refresh_demo`.
4. **Markdown and fenced code highlighting:**
   * Run the syntect Markdown grammar on the full source in the background after 75 ms without edits. Source and its minimap share the resulting colors. Preserve unchanged spans while editing. Use the document parser for immediate highlighting on open and as a fallback for documents over 2 MiB or with lines over 16 KiB. The document parser still determines the boundaries of embedded languages.
   * Highlight the code with syntect in the background, never while rendering. Source, the Code pane in Split, Reader and Visual Editing share the same spans, resolved against the active theme's token palette at render time so that switching themes needs no new analysis.
   * Select the grammar from the first word of the fence's info string, case-insensitively. Read TypeScript, TSX and JSX with the JavaScript grammar, and XAML and MSBuild projects with XML. Leave unknown languages, blocks over 2 MiB and the rest of a block after a line over 16 KiB uncoloured.
   * Load each grammar on first use and keep at most two in memory. Release a grammar after 30 seconds without analysis, independently of the others.
   * Keep the spans of code blocks whose content is unchanged. While a block is being edited, keep its previous spans around the changed bytes until the new analysis arrives 75 ms after the last edit.
   * A code block has a language label and a Lucide copy icon with a **Copy code** tooltip. Clicking the icon copies the code to the clipboard.
5. **Local Image Handling:**
   * Relative image paths resolve against `document.path.parent()`.
   * **Clipboard Paste (`Ctrl+V`) & Drag-and-Drop:** If the clipboard contains an image (`RGBA`/PNG), save it as PNG into `./assets/` relative to the Markdown file (configurable directory name, default `assets`, filename `img-YYYYMMDD-HHMMSS.png`) and insert `![](assets/img-YYYYMMDD-HHMMSS.png)` at the cursor.
6. **Page breaks and exports**
   * **Manual pagination** is available only in the PDF preview. Scissors in the margin indicate where a cut is possible. Hover over a Markdown block to see the cut line and scissors beside the pointer. A single click inserts a standalone `<!-- pagebreak -->` before the block in the source, preserving indentation, line endings and undo history. Skip page starts and never split a block. Reflow and show the new page. The scrollable strip on the right shows numbered thumbnails with the current page highlighted. Click a thumbnail to navigate. A chain between thumbnails marks a manual break. Click it to remove the break and reflow from the preceding page. Automatic page boundaries have no chain. Render thumbnails on demand and keep these controls out of the exported PDF.
   * In the preview, Up/Down selects a cut and `B` inserts it. Delete removes a manual break before the current page. **Undo change** or `Ctrl+Z` reverts the latest pagination edit in this preview. Closing the preview cancels export and keeps the edits in the Markdown document.
   * Recognizes `<!-- pagebreak -->` or `\newpage` as an explicit `BlockKind::PageBreak` (rendered as a subtle dashed page-break divider in the editor and enforced as a hard page break in HTML `@media print` and PDF export). Ignore leading, trailing and duplicate breaks. Markers in fenced code remain literal.
   * Standard packages and `cargo run` include PDF preview and export. Use `--no-default-features` for the lightweight HTML-only application. The palette exports the current buffer including unsaved edits. The CLI accepts `--export-html input.md output.html` and, with PDF enabled, `--export-pdf input.md output.pdf` without opening a preview.
   * **Export PDF** opens a paginated A4 preview with 20 mm margins. Display one page at a time with the current and total page numbers. Navigate with Previous/Next, Left/Right or Page Up/Page Down. Escape cancels. Enter or Export PDF opens the destination picker. Rasterize the visible page in the background and write the PDF from the same Typst layout.
   * **PDF typography.** Use embedded Inter at 11 pt for prose and JetBrains Mono for code, including inline code and keyboard tags. Only these two font families ship with MDen for text, and formulas use New Computer Modern Math, which the lists do not offer. Discover installed fonts once per process during background PDF preparation. Include supported outline fonts whose OpenType permissions allow embedding and subsetting. The text list offers system families and the code list offers monospaced system families. Keep the bundled defaults first and fall back to them if a selection is unavailable. In the preview, click the font names or press `T` or `C` to open the corresponding dropdown. Use arrows, Home, End or Page Up/Down to navigate, Enter or Space to select, and Escape to dismiss the list. Use A− and A+ or the minus and plus keys to adjust the base size from 8 to 18 pt. Reflow the same document and image snapshot after each change, preserving the current page number when possible. Disable export until the new page is ready. Remember these choices for the current window, including after Escape. The CLI uses the defaults.
   * **Export styling.** PDF and HTML use bold navy column headings on a pale blue background, fine grid lines and alternating row shading. Repeated headers keep their styling. Frame code blocks and quotations with light backgrounds and rounded borders. Use a left rule for quotations and color-coded labels, rules and light tints for the five GitHub alert types. Preserve readable text and borders when print backgrounds are disabled.
   * Keep headings with following content, repeat table headers and constrain image height. Keep code, quotes and callouts together when they fit on a page. Allow longer blocks to flow across pages. HTML print CSS requests the same paper and margins, protects table rows and requests at least two lines on either side of a paragraph break. Keep headings with their introductory paragraphs and paragraphs with the images or code examples they introduce when printing HTML. Actual HTML pagination depends on the print engine and print settings.

---

## 5. UI & Rendering Specification (`mden-ui`)

### 5.1 View Modes
Users switch modes instantly via status bar buttons or keyboard shortcuts (`Ctrl+1` through `Ctrl+4`):

| Shortcut | Mode | Behavior |
| :--- | :--- | :--- |
| `Ctrl+1` | **Source** | Raw Markdown editor with optional muted line numbers, active line highlight, soft wrap, and syntax coloring: headings and list markers in the accent color, links and images in the keyword color, bold and formulas in the number color and italic in the keyword color with muted delimiters, inline code in the string color, HTML tags and attributes distinguished, and fenced code highlighted by language. |
| `Ctrl+2` | **Reader** | Centered reading column, zero editing chrome. |
| `Ctrl+3` | **Split** | Side-by-side `Source` (left by default) and `Reader` (right by default) with **AST-anchored bidirectional scroll sync** (interpolating scroll offset via matching `BlockNode.line_range` rather than naive percentage). |
| `Ctrl+4` | **Visual Editing (WYSIWYM)** | Renders the document as formatted blocks; when the caret enters a `BlockNode` (or inline span), that specific element reveals its raw Markdown delimiters (`#`, `**`, `` ` ``, `[text](url)`) in-place for editing without shifting surrounding blocks. |

The **Visual Editing** status control is labeled **Édition visuelle** in French. Its tooltip explains that clicking a block opens its Markdown for editing while the surrounding document stays formatted. Opening a block keeps its rendered height. Lines added while editing it extend its height, and a new block starts one line high. Hovering over the space between two blocks, before the first or after the last, reveals a fine rule across the column and a Lucide plus button in its left margin, with an **Add block** tooltip. Clicking it opens an empty paragraph there for editing, separated from the surrounding blocks by blank lines, in a single undoable edit. Typing Markdown syntax in it, such as `#` or `>`, changes its kind. Leaving it empty removes it without an undo step: moving to another block, pressing `Escape` or `Enter`, or clicking below the document. Clicking below the document also closes the block being edited. The command palette uses **Switch to Visual Editing** or **Passer en édition visuelle**.

Reader, Split, and Visual Editing center the rendered content in a column up to 60 rem wide, including side padding. The **Full width** status-bar control lets the column fill the available pane.

Rendered headings have six distinct sizes, with an italic sixth level. Render each level of a nested block quote with its own inset and left border. Display Markdown images in source order at their natural size, constrained to the reading column and preserving the aspect ratio. Show the optional image title on hover and the alternative text when the image cannot be loaded.

Hovering over rendered link text shows its resolved destination, including for links defined by reference. Use the pointing-hand cursor over links that can be followed in the current mode. In Reader and Split, resolve relative Markdown links against the source document’s directory. Open or select the linked file in MDen and navigate to its anchor if a fragment is present. In Visual Editing, links to other documents and external sites allow editing the source, while anchors in the current document remain navigable.

**Text selection.** In Reader and Split's Reader pane, drag across the rendered text to select it, across blocks if needed. Double-click selects a word and triple-click a line. Keeping the button held after these clicks extends the selection by whole words or lines. Shift+click extends the selection. While dragging, moving the pointer past the top or bottom of the pane scrolls toward it. Draw the selection with the theme's selection color behind paragraphs, headings, list items, table cells, code blocks and expanded metadata. Labels such as list markers, alert titles, disclosure summaries and code block headers are not selectable. Show the text cursor over selectable text. Clicking a link follows it unless the click selected text inside it. Editing the document or opening or closing a section clears the selection. `Ctrl+A` selects the whole document, `Ctrl+C` copies the displayed text and `Ctrl+Shift+C` copies the Markdown source of every block the selection touches. Copied text separates blocks with a blank line, lines and paragraphs inside a block with a line break, and table cells with a tab.

**Selecting in the editors.** Source, the Code pane in Split and the block being edited in Visual Editing select like a text editor. Double-click selects a word, triple-click a whole line including its line break, and keeping the button held extends the selection by whole words or lines. A drag keeps following the pointer outside the editor and scrolls toward it past the top or bottom edge. `Ctrl+←` and `Ctrl+→` move to the previous word start or the next word end, crossing line breaks, and `Ctrl+Home` and `Ctrl+End` move to the start and end of the document. `Ctrl+Backspace` and `Ctrl+Delete` delete to those word boundaries. `Page Up` and `Page Down` move by a pane height. Shift with any of these movements extends the selection.

**Context menus.** Right-clicking opens a menu adapted to the view. Show only the commands that can run, each with its Lucide icon on the left and its shortcut in muted text on the right, with rules between groups. **Paste** appears when the clipboard held text when the menu opened, or an image for a saved document. **Select All** appears unless everything is already selected. Tooltips stay hidden while a context menu is open and return once it closes. Click outside or press `Escape` to dismiss the menu. Changing mode also dismisses it.
  * **Source**, the Code pane in Split and the block being edited in Visual Editing offer **Undo** and **Redo**; **Cut**, **Copy**, **Paste** and **Delete**; **Bold**, **Italic**, **Inline code** and **Link**; then **Select All**. The Quick Open and command palette fields offer the same commands without the Markdown ones. Right-clicking outside the selection first moves the caret under the pointer. Right-clicking inside it keeps the selection. In Visual Editing, right-clicking a rendered block opens it for editing at the pointer, like a click, then opens the same menu.
  * **Reader** and Split's Reader pane offer **Copy**, **Copy as Markdown**, **Copy Link Address** over a link, then **Select All**. Right-clicking keeps the selection.

Animate vertical mouse-wheel notches in the document views, the folder panel, and the document outline with a short ease-out. Accumulate repeated notches in the same direction and respond to reversals immediately. Apply precise trackpad and touch scroll deltas directly, and apply wheel notches directly when the system's reduced-motion preference is enabled. Draw scroll bar grips at low contrast at rest and raise their contrast on hover.

### 5.2 Workspace Chrome
* **Active source line.** Blend the accent over the editor background at 10% in light mode and 7% in dark mode, across all wrapped rows of the current line.
* **Theme.** Choose **System**, **Light** or **Dark** in the MDen settings menu. Default to System and follow changes in the desktop appearance live. Restore the selected mode with the session, migrating the previous `dark` flag to Light or Dark. The command palette's Toggle Theme switches to the opposite explicit mode. In all three modes follow the desktop accent live through the Linux settings portal or Windows UISettings. Fall back to the palette accent when unavailable.
* **Light theme.** Use near-black neutral text on an off-white background. In Source and the minimap, use the accent (blue by default) for headings and list markers, amber for bold, violet for links and italics, and green for inline code.
* **Typography.** Embed Inter and JetBrains Mono in the executable and register them with GPUI on startup on Windows and Linux. Use Inter for interface text and rendered Markdown prose. Use JetBrains Mono for Markdown source, inline code, fenced code blocks, and front matter. Include both SIL Open Font Licenses in the Linux and Windows packages. With the `math` feature, also embed New Computer Modern Math for formulas and ship its GUST Font License and the MiTeX Apache License 2.0 with the packages.
* **Icons.** Use the [Lucide 1.91.0 SVGs](https://github.com/lucide-icons/lucide/tree/1.91.0/icons) for the status bar, sidebar, tab bar, window controls drawn by Mden, editor toolbar and context menus. Embed them through the GPUI asset source. Icon-only commands have tooltips, and the Linux and Windows packages include the Lucide license.
  * Center tooltips horizontally beneath their controls with a four-pixel gap. Place them above the control when space below is insufficient and keep them within the window. Show the shortcut in muted text to the right of the command label when available. Limit tooltips to 24 rem and wrap longer text. A command whose action needs explaining shows its label, then the explanation in muted text below it.
  * Use the default pointer for controls, the text cursor for editing, and resize cursors for dividers.
* **Bar dimensions.** The title bar, status bar, tab strip, tab rows in all layouts, and Markdown toolbar share a height of 2.25 rem. Their buttons fill the row height and use centered 1 rem command icons. Icon-only buttons use square cells with a full-cell hover or selection fill. Labelled status controls expand to fit their text.
* **Window title bar.** Show the MDen name and the full-color MDen logo at 1.25 rem in the settings button. Use the same SVG artwork as the system icons. In MDen’s window decorations, drag the title row outside the window buttons to move the window, or double-click to maximize or restore where supported. With server-side decorations, MDen shows its branding below the system title bar.
  * On Wayland, a floating window with client-side decorations has a thin border in the active theme, rounded corners, and an exterior shadow. Drag an edge or a corner to resize the window. Tiled edges sit flush against their boundaries, and maximized and full-screen windows fill their allocated area. The compositor draws server-side decorations, and Windows supplies its native frame and shadow.
  * Show **Undo** and **Redo** buttons between the MDen settings button and **Open or create**, with `Ctrl+Z` and `Ctrl+Y` in their tooltips. They act on the displayed document and return the focus to the editor. Disable them on the welcome page, in Reader, and when the history has nothing to undo or redo.
  * Place the **Open or create** button with a plus icon to the right of **Redo** in every mode. Show the welcome page in the document area without creating a tab. Click **Open or create** again, press `Ctrl+W`, or select an open tab to return to a document. **Open Markdown** and **Open Folder** are available from the welcome page and through their shortcuts.
  * With **Auto-save** off, show the **Save** icon after **Open or create**, with `Ctrl+S` in its tooltip. Enable it for the displayed untitled document or when the displayed file has unsaved edits. Saving an untitled document opens the native save dialog.
  * Drop local files or a folder from the system file manager onto the workspace. Files open in tabs and existing tabs for the same paths are selected. A dropped folder opens the folder panel at its saved position. Dropping images onto the source editor or an editable block still inserts them into the document.
* **MDen menu.** The **Document** section below the settings offers **Export HTML** and **Export PDF** (when enabled). These commands use the same actions as the palette. They are disabled on the welcome screen. Click or press Enter or Space to close the menu and run the focused command. Open it from the **MDen** button in the title bar or **Open Settings** in the command palette. The **Spell checking** switch, below **Markdown completion**, turns the underlines and corrections on or off; it is on by default and restored with the session. The **Markdown completion** switch uses the Oxyde-style sliding thumb and controls delimiter pairing, suggestions, and template commands in editing modes. Enable it by default and restore the preference with the session. List continuation is always available. Click outside or press `Esc` to dismiss the menu.
  * **Auto-save** is enabled by default, including for sessions without a saved preference. It writes edited documents with a file path after one second without further edits, including in inactive tabs. It preserves the file's line endings and leaves external changes for the user to resolve. Untitled documents can be assigned a file path with **Save** or **Save As…**. Store the preference as `auto_save` in `session.toml`.
  * The **Language** dropdown offers **Français** and **English**. The choice immediately updates the interface, including command palette labels and search, and is saved with the session on close. On first launch or when restoring a session without a language preference, use French for a French system locale and English otherwise.
  * Tab and Shift+Tab move between controls. Enter or Space toggles a switch or opens a dropdown, the arrow keys move the highlight, and Enter or Space confirms. Escape first closes the dropdown, then dismisses the settings menu.
  * The interface uses embedded Fluent catalogs. English messages fall back to French if a translation is missing. Markdown contents are independent of the interface language.
* **Document tabs.** Horizontal tabs span the full workspace width above or below the document and both navigation panels, including stacked panels. Vertical tabs occupy the outer left or right edge. Use the theme’s muted text color for inactive tab titles in both orientations. Show only the most important indicator after the title: the disk warning, then the dirty dot, then the reload dot. Outline a tab whose file is missing or unreadable in the danger color on all four sides, one rule inside its edges so dividers and window borders do not hide it, and tint its background with it instead. Size each horizontal tab to its title, dirty indicator and close button, between 9.75 rem and 16 rem, and truncate longer titles with an ellipsis.
  * Drag the fixed grip before the scroll arrows to move the entire tab bar to any of the four highlighted edges. Show a vertical grip for horizontal tabs and a horizontal grip for side tabs, at 50% opacity. Escape or release outside a target cancels the move. Keep the active tab visible and restore the position with the session. Restore older sessions with vertical tabs on the left.
  * When the tabs overflow, show a scroll arrow at each end of the bar. Use left and right arrows for horizontal tabs and up and down arrows for vertical tabs on either side. Use the theme’s border color to separate each arrow from the tabs, including when the arrow is disabled. Keep both buttons visible while the bar overflows, and dim and disable the button pointing past the current end. Each click smoothly scrolls about three quarters of the visible strip, with a minimum step of 5 rem. The mouse wheel and trackpad also scroll the strip along its layout axis. Follow the system’s reduced-motion preference.
  * Show the welcome page at startup with no document and in every new tab opened with `Ctrl+N`. From the welcome page, **New document** starts editing in a new tab or reuses the current welcome tab when available. Opening a file selects its existing tab, reuses the current welcome tab, or opens a new tab. Opening a file preserves the folder panel's visibility and the explicitly opened folder. Opening a folder shows the left folder panel.
  * Center the full-color MDen logo at 5 rem above the welcome page heading.
  * Give **Open Markdown**, **Open Folder** and **New document** a Lucide icon. Show the shortcuts of the first two in muted text after their labels.
  * Shorten recent paths longer than 42 characters in the middle, keeping their first 10 and last 31 characters.
  * List up to eight recently opened files and eight explicitly opened folders on the welcome page, newest first. Selecting an entry opens it in MDen and moves it to the top of its list. The session saves the lists and restores welcome tabs.
  * Check recent paths in the background when the welcome page appears or the window becomes active on that page. Mark missing and inaccessible paths in their rows. Selecting an entry tries to open it and updates the row on failure. Use the cross at the end of a row to remove that entry or **Clear history** to empty both lists. These actions change the history saved with the session and leave files and folders on disk.
  * Drag a tab to reorder it in either orientation. A preview follows the pointer, other tabs slide aside at the destination, and holding the pointer at a scroll edge reveals additional tabs. Releasing outside the strip cancels the reorder. Keep the active tab selected and restore the order with the session.
  * Drag the divider between a vertical tab strip and the document to resize the strip. Double-click the divider to fit the longest tab label within the available space. Truncate labels with an ellipsis when space is limited. Use the same width for left and right layouts and restore it with the session.
  * Show the full file path in each saved tab’s tooltip. Align the 2.25 rem close button with the right edge of each tab. Middle-click also closes the tab through the same unsaved-changes dialog. The view mode selector lives in the status bar.
  * Right-click a tab for **Save** and **Save As…**, with their shortcuts in muted text, kept 1.5 rem from the labels; the menu widens to fit them. Both commands apply to that tab. **Save** appears only when its document has unsaved changes.
* **Closing.** When exiting the application, store any unsaved changes as drafts in the session and restore them on next launch, regardless of the auto-save setting. Close without prompting after the session is saved. Once the last window has closed, remove the single-instance endpoint and exit the process directly, skipping the GPU teardown, which some Vulkan drivers block on for seconds. If the session cannot be saved, keep the window open and display the error. When closing an individual tab with unsaved changes, display the **Cancel** and **Discard** modal in the active theme. Cancel has initial keyboard focus, Tab cycles through the buttons, and Escape cancels.
* **Error messages.** Display workspace errors, including file watcher failures, in a modal in the active theme. Show the localized title and the error details. Focus **OK** initially and allow Escape to dismiss the modal. Wait for any open dialog to close before displaying queued errors, one at a time. Report the same file watch registration failure again only if a retry succeeds or returns a different error in the meantime.
* **Folder panel (`Ctrl+Shift+B`).** Show the open folder's name above its tree, with the full path in a tooltip and a **Change Folder…** command. With no folder open, offer **Open Folder**. Use a chevron pointing toward the docked edge on the right of the header to hide the panel and keep the folder active.
  * Keep the displayed document if it belongs to a newly opened folder. Otherwise show the folder's name on the welcome page and invite the user to select a file from its tree. Keep existing documents and drafts in their tabs. When the displayed file is outside the explicitly opened folder or there is no explicitly opened folder, show the file's parent folder automatically. Keep the explicitly opened folder for the welcome page, drafts, and its own files. Returning to it restores its expanded branches and scroll position. Save the explicitly opened folder in the session.
  * Show `.md` files, matching the extension case-insensitively, and their enclosing folders. Put folders before files at each level. Use one indented row per entry. Start with subfolders collapsed when opening a different folder or restoring a session. Click a folder row to expand or collapse it and a file row to open the document. Render rows on demand as they enter the viewport and size the scrollbar for the expanded tree.
  * Highlight the active file when its row is visible. **Reveal Active File** in the header uses the Lucide Locate Fixed icon, expands the file's enclosing folders, and scrolls its row into view. Enable the command when the active document is indexed in the tree. Switching tabs preserves the branches and panel scroll position. Update the tree and the Quick Open index automatically when Markdown files or their enclosing subfolders are added, removed, moved, or renamed on disk.
* **Document outline.** Use **Document Outline** immediately to the right of the folder icon in the status bar to toggle the panel. On narrow document panes, a separately docked left or right outline overlays the document. Show the active document's name and its interactive `H1`–`H6` table of contents. Highlight the section containing the caret while the caret is on screen, in Source, Split's source pane or the block being edited in Visual Editing. Otherwise, and in Reader, highlight the section at the top of the view. Scroll the outline to the highlighted heading only when it changes. Render heading rows on demand as they enter the visible area and size the scrollbar for the full outline. Use a chevron pointing toward the docked edge in the header to hide the outline. Hide the outline on the welcome page.
* **Panel names.** Add 0.5 rem of padding above the folder and document names and 0.75 rem below them before their lists.
* **Layout lock.** A Lucide open or closed lock at the far right of the status bar, after a group rule, shows the current state. Start unlocked and remember the state with the session. Locking hides panel and tab bar grips, disables dragging panel titles and frees the grip space for tabs. Resizing, individual tab reordering and Markdown toolbar movement remain available.
* **Drop targets.** Use square corners and 0.25 rem margins, with a single 0.25 rem gap between stacked panel targets. Top and bottom tab bar targets each occupy 10% of the available height.
* **Panel placement.** Start with Folder on the left and Document Outline on the right. Render both panel grips at 50% opacity. Leave 0.5625 rem between the grip button and the panel title. Drag the Lucide GripVertical handle or the panel title to the left or right edge. Keep the entire edge sensitive to drops. Restore legacy top or bottom placements to the default side for each panel. Show a floating title and highlight the target under the pointer. On an occupied edge, drop on either half to choose the order. Stack panels vertically on either side. Escape or release outside the targets cancels the move. Keep the two status bar buttons in place. Share the layout across documents and save positions, order, split ratio, sizes and visibility in the session.
* **Panel sizes.** Drag the inner edge to resize a panel or group. Double-click to fit the labels of a side panel. A shared group uses the folder panel's outer size. Drag its internal divider to resize the two panels or double-click to divide the space equally.
  * Hover over clipped tree entries, the outline document name, or outline headings to read the full label in a tooltip. The workspace folder name tooltip also shows its full path. The tooltip for a clipped nested tree entry includes its relative path.
* **Command Palette & Quick Open:**
  * `Ctrl+P`: Fuzzy file finder across the current Folder panel's folder, including the parent of a standalone file. If there is no folder in the current context, prompt for one before searching.
  * `Ctrl+Shift+P`: Fuzzy command launcher (switch mode, toggle theme, export HTML/PDF, toggle word count).
  * With Markdown completion enabled, provide commands to insert a 3-column table, a fenced code block with its language selected for editing, and a note callout.
* **Status Bar (Hideable via Zen Mode `F11`):**
  * Active mode selector, line/column indicator, word count, estimated reading time (`words / 220 min`), encoding (`UTF-8`), and line ending (`LF`/`CRLF`).
  * Vertical rules separate the navigation panel controls, view modes, and view tools. Leave 0.1875 rem on each side of a rule.
  * The Source and Reader controls follow the left-to-right pane order in Split. **Swap split panes** is available in Split's status bar and from the command palette. Swapping the panes keeps the divider in place, and the session restores the chosen order.
* **Code minimap.** The MDen menu switch is off by default and restored with the session. In Source and the Code pane in Split, show a miniature overview of wrapped lines along the right edge. Keep rows compact at the top and compress only when the document exceeds the pane height. Use the source syntax colors, with number and keyword colors for bold and italic text respectively. Highlight the visible region at the same scale. Click to jump or drag to scroll, preserving Split synchronization.
* **Markdown toolbar.** Show the floating toolbar by default at the top center of the Source editor, the Code pane in Split, or Visual Editing, which share its position and dock. In Visual Editing, the tools apply to the block being edited and are disabled while no block is open. Drag the grip on the left to move the toolbar within the pane. The grip is half as wide as a standard button and displays its 1 rem icon at 50% opacity. Save each coordinate as a fraction of the available travel so the position follows the pane across resizing, layout changes and sessions. Dock the toolbar at the top, bottom, left or right edge of the pane when the dragged pointer enters the half-bar-high zone along that edge, the nearest edge winning in a corner; a floating toolbar already resting in a zone does not dock until the pointer enters it again. Docked, the toolbar has square corners, no shadow and a full-length background with a border toward the text, and the editor makes room for it. The default dock is the top edge, above the first line, with the controls centered. At the left and right edges, stack the tools vertically, with a horizontal grip at the top, horizontal group rules, up and down scroll arrows, and open the table picker toward the text. The controls slide along their dock, which keeps its edge when they reach a corner, and the toolbar undocks once the pointer leaves the zone by more than 0.25 rem. Keep the grip visible when the tools overflow and scroll along the bar. Save the dock with the position; sessions without one dock at the top when the vertical position is zero. Toggle it with the pilcrow icon in the status bar or **Toggle Markdown toolbar** in the command palette. Restore the preference with the session. The toolbar provides, in four groups: bold, italic, strikethrough and inline code; fenced code, quotes and headings H1–H6; bulleted lists, numbered lists and task lists; links, images, horizontal rules and tables. Separate these groups with the short vertical rule used between status bar groups. A last group holds the HTML button, whose drop-down menu inserts tags that GitHub and MDen both render: `<ins>` (underline), `<mark>`, `<sub>`, `<sup>` and `<kbd>` around the selection or a selected placeholder, then `<br>` after the selection, a `<a name="anchor"></a>` anchor with its name selected, and a `<details>` section around the selected lines with its summary selected. Each item shows its tag in muted text, and the menu opens away from the docked edge and closes on a choice, an outside click or a second click on the button.
  * Keep the commands in a single row. When the pane is too narrow, keep both scroll arrows visible and dim and disable the arrow that points past the current end. Animate arrow clicks and mouse-wheel notches with a short ease-out. Apply precise trackpad deltas directly and follow the system’s reduced-motion preference.
  * The grid button opens an attached picker for up to 8 columns and 8 rows. The selected row count includes the GFM header. Click a cell to insert the table, or use the arrow keys and Enter. Escape or a click outside dismisses the picker. Insertion places the caret in the first header cell and can be undone in one step.

### 5.3 Default Keybindings
* `Ctrl+N` / `Ctrl+O` / `Ctrl+Shift+O` / `Ctrl+S` / `Ctrl+Shift+S` / `Ctrl+W`: New, Open file, Open folder, Save, Save As, Close tab.
* `Ctrl+1` / `Ctrl+2` / `Ctrl+3` / `Ctrl+4`: Source, Reader, Split, Visual Editing.
* `Ctrl+Z` / `Ctrl+Y` (`Ctrl+Shift+Z`): Undo / Redo.
* `Ctrl+A` / `Ctrl+C` / `Ctrl+X` / `Ctrl+V`: Select all, copy, cut and paste in the editors. In the rendered document, `Ctrl+A` and `Ctrl+C` select and copy the displayed text, and `Ctrl+Shift+C` copies the touched blocks as Markdown.
* `Ctrl+←` / `Ctrl+→` / `Ctrl+Home` / `Ctrl+End` / `Ctrl+Backspace` / `Ctrl+Delete` / `Page Up` / `Page Down`: Move or delete by word, move to the document start or end, move by a pane height. Add `Shift` to extend the selection.
* `Ctrl+F` / `Ctrl+H`: Find / Find & Replace bar.
* `Ctrl+B` (in editor with selection) / `Ctrl+I` / `Ctrl+K` / `Ctrl+E`: Wrap selection in `**bold**`, `*italic*`, `[link](url)`, or `` `code` ``.
* `Ctrl+Shift+B` toggles the folder panel.
* `Ctrl++` / `Ctrl+-` / `Ctrl+0`: Zoom editor & reader font scale.

---

## 6. Cross-Platform System Integration (`mden-app`)

### 6.1 Single-Instance IPC
Run one primary instance per user and graphical session. A later launch with a file path forwards the open request to the primary instance, which opens the file in a tab. Resolve relative paths against the sender's working directory and preserve native file names during transport.

* **Windows 11.** Use a local named pipe with a name scoped to the user and Windows session. Restrict access to that logon session.
* **Linux / Wayland.** Use a Unix socket at `$XDG_RUNTIME_DIR/mden-<session>.sock` with a stable key derived from the Wayland display socket. When an `XDG_ACTIVATION_TOKEN` is available, forward it with the open request. Use the existing surface to request `xdg-activation` through GPUI or a Wayland adapter in `mden-app` where supported. The file opens regardless of whether focus is available. See the [Wayland activation protocol](https://github.com/wayland-mirror/wayland-protocols/blob/main/staging/xdg-activation/xdg-activation-v1.xml).
* **Concurrent launch and recovery.** Claim primary ownership atomically within the session. If the primary is still starting, the secondary retries the connection with a timeout. Recover from a stale socket only after confirming ownership is available. Acknowledge accepted requests before the secondary exits.

### 6.2 External File Watcher
* Watch the current folder recursively with `notify`, including when the folder is inferred from the first file opened. Keep watching the parent directories of open files outside that tree so an atomic replacement of a file preserves its subscription.
* Group events in `300 ms` batches and rebuild the folder index in the background when its contents may have changed. Recheck the index and open files when the window regains focus to catch missed events.
* **Clean buffer (`!dirty`):** Reload automatically from disk while preserving viewport scroll anchor.
* **Changes since the last reload.** Compare the reloaded document with the previously displayed text, block by block. In Reader, Split's Reader pane and Visual Editing, mark added blocks with a bar in the string color and rewritten blocks with a bar in the theme’s blue `modified` color in the left margin, and removed blocks with a short horizontal rule in the danger color where they disappeared, including when a run of blocks was replaced by fewer blocks. In Source and Split's Source pane, draw the same marks between the line numbers and the text, across every line of the changed blocks, and the removal rule above the line where blocks disappeared. Frontmatter changes mark the metadata block. Further reloads add to the marks, comparing with the text displayed before the first marked reload. Editing the document or **Acknowledge** clears the marks; the reloaded text is unchanged and the marks cannot be shown again.
  * The disk warning and the change navigation float in a notice centered at the bottom of the document pane, above the status bar or the bottom tab strip. The folder panel, the outline and side tabs do not shift it off the document's center. When both are present, the disk warning is the upper row and the change navigation the lower one, separated by a rule. The notice is hidden on the welcome page. To catch the eye, it rises from below with a spring, overshoots its place and settles whenever a group appears or a new reload marks changes, including when a tab with a warning is selected. The warning message also appears in its tooltip.
  * While changes are marked, the notice shows the number of changes with a tooltip giving the reload time. A button after the counter is split horizontally: its upper half, **Previous change**, and its lower half, **Next change**, cycle through the changes, scroll the document to each one, and show its kind and position (`Addition 2 of 3`, `Modification 2 of 3`, `Removal 2 of 3`). The counter reserves room for its longest usual label so the commands keep their place while navigating. The dot before the counter takes the color of the change reached, or before navigating, the color shared by every change, otherwise the muted color. **Acknowledge**, a text command whose tooltip says the changes are taken into account and their marks removed, follows the navigation button.
  * A tab reloaded while another tab is displayed shows a hollow accent dot after its title and **Reloaded from disk** in its tooltip until it is selected.
* **Dirty buffer (`dirty`):** Show a danger-colored warning icon after the tab title and the message in its tooltip. The reload notice shows the warning with **Reload** and **Keep my version**. Keeping the user's version allows the next save to overwrite the file.
* **Missing file:** Keep the tab and its text open. Strike through the tab title and outline and tint the tab in the danger color. The reload notice offers **Save As…** to keep the text elsewhere and **Ignore**, after which saving recreates the file. The warning remains until the file reappears or the text is saved.
* **Unreadable file:** Keep the open text, outline and tint the tab in the danger color, and offer **Try again** and **Ignore** in the reload notice.

### 6.3 Configuration Schema (`config.toml`)
```toml
[general]
default_view_mode = "live_preview" # "reader" | "source" | "split" | "live_preview"
theme = "system"                   # "system" | "light" | "dark"

[editor]
font_family = "JetBrains Mono"
font_size = 14.0
line_height = 1.5
tab_size = 4
show_line_numbers = true
assets_dir = "assets"

[reader]
font_family = "Inter"
font_size = 16.0
line_height = 1.65
```

---

## 7. Phased Implementation Plan

Execute milestones sequentially. Do not proceed to the next milestone until all verification checks for the current milestone pass.

### Milestone 1 — Workspace Scaffold & `mden-core`
* Initialize Cargo workspace with `mden-core`, `mden-ui`, `mden-export`, `mden-app`.
* Implement `Document`, `Rope` editing, coalesced `UndoStack`, `pulldown-cmark` AST block indexer, `OutlineItem` extractor, and `SearchEngine`.
* **Verification.** Run `cargo test -p mden-core` headlessly. Cover edits, undo/redo, byte ranges, repeated blocks, distant reference changes, parsing of the Markdown extensions in §4, and search. Benchmark parsing and block indexing as described in §3.2.

### Milestone 2 — GPUI Window, Theme Engine & Reader/Source Views
* Open a window through `gpui_platform::application()` and implement the title bar specified in §5.2.
* Implement `Theme` loader (`dark.toml`, `light.toml`).
* Build virtualized `Reader` view (headings, paragraphs, lists, blockquotes, callouts, images, highlighted code blocks) and `Source` view (cursor movement, selection, copy/paste, keyboard shortcuts).
* **Verification.** Run `cargo check --workspace` on Windows 11 and Linux. Inspect the resolved Linux Cargo features to ensure GPUI builds with Wayland alone, then launch in a native Wayland session. Measure startup, peak memory, scrolling, typing, and binary size against §1 using the standard and large-file corpus as specified there.
* Verify on Windows 11 and native Wayland that the title bar moves the window from the app label and empty space, the system buttons remain clickable, and double-click maximizes or restores where supported. Repeat at minimum window width.
* Verify that changing a distant link reference updates the rendered block, that supported HTML images render, that HTML export sanitizes raw HTML, and that `Ctrl+B` applies bold to the current editor selection.

### Milestone 3 — Split View, AST Scroll Sync & Workspace Navigation
* Implement `Split` view with bidirectional scroll sync mapped via `BlockNode.line_range`.
* Add the separate document tab row, folder panel, live document outline, and fuzzy `Quick Open` (`Ctrl+P`).
* Wire the `notify` file watcher and native open/save dialogs described in §2.
* **Verification:** Scrolling either pane in `Split` view tracks the exact corresponding block regardless of tall images or code blocks.
* Verify that overflowing tabs remain reachable, that opening, selecting, or closing tabs leaves the title bar available for dragging, and that `Ctrl+Shift+B` toggles the folder panel.

### Milestone 4 — Visual Editing (WYSIWYM) & Interactive GFM
* Implement `LivePreview` mode: render blocks in reader layout while dynamically swapping only the active cursor block/inline element to raw source editing without layout jitter.
* Implement clickable task list checkboxes, `Tab`-navigable auto-aligned Markdown tables, and `Ctrl+V` clipboard image pasting into `./assets/`.
* **Verification:** Editing headings, bold spans, links, and checkboxes in `LivePreview` updates `Document::rope` cleanly with full undo/redo support.

### Milestone 5 — Single-Instance IPC, Export & Packaging
* Implement single-instance forwarding as specified in §6.1 on Windows 11 and native Wayland.
* Implement `mden-export` standalone HTML exporter (with `@media print` page-break support) and `typst` PDF export (enabled by default in `mden-app`).
* Configure release profile and OS packaging metadata (`.desktop` + mime-type on Linux; `.exe` + file associations on Windows).
* Use the MDen logo for the Linux launcher (SVG and 48 px PNG in `hicolor`), and embed the multi-resolution icon in the Windows executable and installer. GPUI uses the executable icon for the Windows window, and the Start menu shortcut and Markdown file association reference the same executable.
* **Verification.** Test forwarding of relative paths, concurrent launches, and relaunch after a crash on both platforms. On Wayland, verify that the file opens regardless of focus and test activation with a token on a compositor that supports it. Re-run the §1 benchmarks on the completed application.

---

## 8. Coding Conventions for AI Agents

See [AGENTS.md](AGENTS.md) for repository conventions and verification commands.

1. **No Panics in Library Crates:** Never use `.unwrap()` or `.expect()` in `mden-core`, `mden-ui`, or `mden-export`; propagate errors via `thiserror` or `anyhow`.
2. **Strict Separation:** Never import `gpui` inside `mden-core` or `mden-export`.
3. **Byte-offset safety.** Validate UTF-8 byte ranges with `Rope::get_byte_slice` before converting them to character offsets for edits.
4. **Implementation verification.** Run the checks in [AGENTS.md](AGENTS.md).
