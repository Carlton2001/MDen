# Rendering

How MDen parses Markdown and draws it in Reader, Split and Visual Editing. Editing behaviour is in [editing.md](editing.md), exports in [export.md](export.md).

## Markdown support

* Support tables, task list items, strikethrough with one or two tildes, literal autolinks for URLs and email addresses, and `tagfilter` for disallowed raw HTML. These are the five [GFM extensions](https://github.github.com/gfm/). Preserve the source byte ranges for literal autolinks. Enable footnotes (`[^1]`) and GitHub alerts as additional features.
* **Raw HTML.** HTML export applies GFM `tagfilter`, then sanitizes the resulting HTML. It retains safe elements such as HTML tables and definition lists. Reader (including Split), Visual Editing, and PDF interpret the supported HTML elements below and display remaining raw HTML as literal text. HTML comments are hidden in rendered views, apart from the page break marker which retains its designated behavior.
* **Inline HTML.** Render `<br>` as a line break and format supported inline tags, including `<sub>`, `<sup>`, `<ins>`, and `<kbd>`. Resolve `[label](#name)` to an explicit `<a name="name"></a>` anchor or a generated heading anchor. Explicit anchors are available in link suggestions and do not appear in the outline.
* **Images.** Render standalone `<img>` blocks, optionally wrapped in `<p align="center">` or `<p align="right">`, and `<picture>` with `<source>` variants for `prefers-color-scheme`. Resolve local paths relative to the document and allow HTTP(S) images in Reader, Visual Editing, and HTML export. Honor pixel and percentage widths within the reading column. Reader tries the selected theme image, then the fallback `<img>`, and displays `alt` text if loading fails. HTML export embeds readable local images, and PDF uses the local light variant or local fallback image. PDF maps raster pixels and explicit HTML pixel widths at 96 px per inch. Percentage widths use the available column. Respect left, center and right alignment and scale oversized images down proportionally to fit the printable area.
* **Collapsible sections.** Render top-level `<details>` and `</details>` on their own lines as a collapsible section in Reader, Split, and Visual Editing. A single-line `<summary>…</summary>` immediately after the opening tag supplies its text label. Separate the body with blank lines as for other CommonMark HTML blocks. Render the body as Markdown, including nested sections. Sections start collapsed unless `<details open>` is present. Toggling a section does not edit the document. HTML export emits native collapsible sections, and PDF export includes the summaries and bodies in full.
* **Lists:** In rendered views, put each bullet, number or checkbox in its own column so that wrapped lines and nested content align with the item's text. Separate items with a small vertical gap.
* **Interactive Task Lists:** Display rounded checkboxes in place of list markers. Checked boxes use the accent color and a Lucide check mark. Clicking a rendered `- [ ]` / `- [x]` checkbox mutates the exact `[ ]` $\leftrightarrow$ `[x]` byte in `Document::rope` without disrupting cursor focus or scroll position.
* **Formulas.** Parse `$…$` as inline and `$$…$$` as display formulas with pulldown-cmark's math extension: a `$` followed by a space does not open a formula, and `\$` writes a literal dollar. Write formulas in LaTeX; MiTeX converts them to Typst, whose layout uses the embedded New Computer Modern Math font at 1.15 times the size of the surrounding text. In Reader, Split and Visual Editing, draw them as vector masks in the text color (the link color inside a link), so they stay sharp at any zoom and follow the theme; explicit LaTeX colors are ignored. Inline formulas reserve their width in the line with no-break spaces, sit on its baseline and never wrap; a tall inline formula may overlap the neighbouring lines. Display formulas are centred on their own line and scroll horizontally when wider than the column. A formula Typst cannot typeset shows its source in monospace in the danger color. Copying a selection that touches a formula copies its whole source with its dollars. In Visual Editing, clicking a display formula opens its block. HTML export embeds each formula as an SVG image in the text color with its source as `alt`, and invalid ones as `<code>`. PDF typesets formulas natively and shows invalid ones as raw source. Source colors formulas as a whole in the number color, and spell checking skips them. Without the `math` feature, formulas show their source in monospace without the error color.
* **Footnotes.** Number references and definitions in encounter order in the rendered document. Repeated references share one number. Clicking a superscript reference navigates to its definition. HTML uses linked superscripts and PDF places notes at the foot of the page.
* **Nested blocks.** Preserve heading levels, rules, table layout, code labels, copy controls and independent syntax highlighting inside lists, quotations and alerts.

### Tables

* Use a shaded bold header, a fine grid and alternating row fills. Render with column alignment (`Left`, `Center`, `Right`).

### Front matter

* Detect leading `---` (YAML) or `+++` (TOML) blocks. Reader and the rendered pane in Split show a localized Metadata panel, initially collapsed. Expanding it reveals the original contents in monospace. Visual Editing keeps the contents visible for editing.

### Alerts

* Parses GitHub/Obsidian blockquote syntax: `> [!NOTE]`, `> [!TIP]`, `> [!IMPORTANT]`, `> [!WARNING]`, `> [!CAUTION]` with a blue, green, purple, amber or red accent respectively. Reader, Split, Visual Editing, HTML and PDF share the same Lucide icons, title and rule colors and tinted backgrounds. The app uses separate dark colors and localized titles. Exports keep the English alert labels and light print colors.

### Page breaks

* Recognizes `<!-- pagebreak -->` or `\newpage` as an explicit `BlockKind::PageBreak` (rendered as a subtle dashed page-break divider in the editor and enforced as a hard page break in HTML `@media print` and PDF export). Ignore leading, trailing and duplicate breaks. Markers in fenced code remain literal.

## Syntax highlighting

* Run the syntect Markdown grammar on the full source in the background after 75 ms without edits, only while a view shows the source: Reader highlights its code blocks alone, and the full analysis starts on switching to another mode. Source and its minimap share the resulting colors. Preserve unchanged spans while editing. Use the document parser for immediate highlighting on open and as a fallback for documents over 2 MiB or with lines over 16 KiB. The document parser still determines the boundaries of embedded languages.
* Highlight the code with syntect in the background, never while rendering. Source, the Code pane in Split, Reader and Visual Editing share the same spans, resolved against the active theme's token palette at render time so that switching themes needs no new analysis.
* Select the grammar from the first word of the fence's info string, case-insensitively. Read TypeScript, TSX and JSX with the JavaScript grammar, and XAML and MSBuild projects with XML. Leave unknown languages, blocks over 2 MiB and the rest of a block after a line over 16 KiB uncoloured.
* Load each grammar on first use and keep at most two in memory. Release a grammar after 30 seconds without analysis, independently of the others.
* Keep the spans of code blocks whose content is unchanged. While a block is being edited, keep its previous spans around the changed bytes until the new analysis arrives 75 ms after the last edit.
* A code block has a language label and a Lucide copy icon with a **Copy code** tooltip. Clicking the icon copies the code to the clipboard.

## View modes

Users switch modes instantly via status bar buttons or keyboard shortcuts (`Ctrl+1` through `Ctrl+4`):

| Shortcut | Mode | Behavior |
| :--- | :--- | :--- |
| `Ctrl+1` | **Source** | Raw Markdown editor with optional muted line numbers, active line highlight, soft wrap, and syntax coloring: headings and list markers in the accent color, links and images in the keyword color, bold and formulas in the number color and italic in the keyword color with muted delimiters, inline code in the string color, HTML tags and attributes distinguished, and fenced code highlighted by language. |
| `Ctrl+2` | **Reader** | Centered reading column, zero editing chrome. |
| `Ctrl+3` | **Split** | Side-by-side `Source` (left by default) and `Reader` (right by default) with **AST-anchored bidirectional scroll sync** (interpolating scroll offset via matching `BlockNode.line_range` rather than naive percentage). Each block spans its lines and the blank lines before the next block, so the Reader keeps moving while Source scrolls across them. |
| `Ctrl+4` | **Visual Editing (WYSIWYM)** | Renders the document as formatted blocks; when the caret enters a `BlockNode` (or inline span), that specific element reveals its raw Markdown delimiters (`#`, `**`, `` ` ``, `[text](url)`) in-place for editing without shifting surrounding blocks. |

The **Visual Editing** status control is labeled **Édition visuelle** in French. Its tooltip explains that clicking a block opens its Markdown for editing while the surrounding document stays formatted. Opening a block keeps its rendered height. Lines added while editing it extend its height, and a new block starts one line high. Hovering over the space between two blocks, before the first or after the last, reveals a fine rule across the column and a Lucide plus button in its left margin, with an **Add block** tooltip. Clicking it opens an empty paragraph there for editing, separated from the surrounding blocks by blank lines, in a single undoable edit. Typing Markdown syntax in it, such as `#` or `>`, changes its kind. Leaving it empty removes it without an undo step: moving to another block, pressing `Escape` or `Enter`, or clicking outside the blocks. Clicking outside the blocks, beside the column, between two blocks or below the document, also closes the block being edited. The command palette uses **Switch to Visual Editing** or **Passer en édition visuelle**.

Reader, Split, and Visual Editing center the rendered content in a column up to 60 rem wide, including side padding. The **Full width** status-bar control lets the column fill the available pane.

Rendered headings have six distinct sizes, with an italic sixth level. Render each level of a nested block quote with its own inset and left border. Display Markdown images in source order at their natural size, constrained to the reading column and preserving the aspect ratio. Show the optional image title on hover and the alternative text when the image cannot be loaded.

Hovering over rendered link text shows its resolved destination, including for links defined by reference. Use the pointing-hand cursor over links that can be followed in the current mode. In Reader and Split, resolve relative Markdown links against the source document’s directory. Open or select the linked file in MDen and navigate to its anchor if a fragment is present. In Visual Editing, links to other documents and external sites allow editing the source, while anchors in the current document remain navigable.

**Text selection.** In Reader and Split's Reader pane, drag across the rendered text to select it, across blocks if needed. Double-click selects a word and triple-click a line. Keeping the button held after these clicks extends the selection by whole words or lines. Shift+click extends the selection. While dragging, moving the pointer past the top or bottom of the pane scrolls toward it. Draw the selection with the theme's selection color behind paragraphs, headings, list items, table cells, code blocks and expanded metadata. Labels such as list markers, alert titles, disclosure summaries and code block headers are not selectable. Show the text cursor over selectable text. Clicking a link follows it unless the click selected text inside it. Editing the document or opening or closing a section clears the selection. `Ctrl+A` selects the whole document, `Ctrl+C` copies the displayed text and `Ctrl+Shift+C` copies the Markdown source of every block the selection touches. Copied text separates blocks with a blank line, lines and paragraphs inside a block with a line break, and table cells with a tab.

## Scrolling

Animate vertical mouse-wheel notches in the document views, the folder panel, and the document outline with a short ease-out. Accumulate repeated notches in the same direction and respond to reversals immediately. Apply precise trackpad and touch scroll deltas directly, and apply wheel notches directly when the system's reduced-motion preference is enabled. Draw scroll bar grips at low contrast at rest and raise their contrast on hover.
