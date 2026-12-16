# MDen

MDen is a native Markdown editor for Windows 11 and Linux (Wayland), built in Rust with [GPUI](https://www.gpui.rs/). Write in plain text, keep a live preview beside your source, or edit one block at a time with the rest of the page formatted.

![MDen in dark mode showing Markdown source beside a rendered hiking itinerary with a table, a tip, and highlighted Rust code](docs/mden-split-view.webp)

## Writing and reading

- **Four views.** Write Markdown in Source, read a formatted page in Reader, or use Split to scroll the source and preview together. In Visual Editing, click a block to edit its Markdown while the surrounding text stays formatted.
- **Markdown tools.** Insert tables, links, images, task lists, and fenced code from the toolbar. Render GitHub-style alerts, footnotes, and mathematical formulas.
- **Editing tools.** Check spelling, find and replace text, and navigate long documents with the heading outline or the optional source minimap.
- **Export.** Preview the paginated document before saving a PDF, or export it as HTML.

## Make the workspace your own

Drag the tab bar to any window edge and reorder tabs horizontally or vertically. Move the folder tree and document outline to either side, stack them together, or resize them independently. Float the Markdown toolbar over the editor or dock it to any edge of the pane.

Swap the source and preview panes, adjust their widths, and lock the panel and tab bar positions. MDen remembers your layout, open tabs, and unsaved drafts between sessions. The interface is available in English and French.

## Files and folders

Open a folder and use Quick Open to jump between files. MDen watches the entire folder tree and keeps track of open files outside it, even when another application replaces a file on disk.

- **No unsaved edits?** MDen reloads the file, keeps your reading position, and marks added or rewritten blocks so you can jump between changes.
- **Local edits in progress?** Choose whether to reload from disk or keep your version.
- **File moved or deleted?** The tab stays open so you can save the text elsewhere.

## Syntax highlighting

MDen highlights Markdown and fenced code in the background. As you type, it reuses earlier parsing results and updates the affected lines. The editor, minimap, and rendered code blocks share the same theme colors.

Label a code fence with a language name, extension, or alias such as `rust`, `ts`, `csharp`, or `pwsh`. MDen can also recognize scripts by their first line. Unknown languages fall back to plain text.

<details>
<summary>Browse all 228 bundled grammars for programming languages, markup, data files, configuration, and tool output</summary>

These are the grammar names in the Syntect and two-face packs. Some languages have several variants. For example, TypeScriptReact covers TSX, and Bourne Again Shell covers Bash.

**A–C** · ActionScript, ACUCOBOL, Ada, Apache Conf, AppleScript, ARM Assembly, AsciiDoc (Asciidoctor), ASP, Authorized Keys, AWK, Batch File, BibTeX, Bourne Again Shell (bash), C, C#, C++, Cabal, Caddyfile, camlp4, Cargo Build Results, CFML, CFML Script, CFML Script (Tags), Clojure, CMake, CMake C Header, CMake C++ Header, CMakeCache, CMakeCommands, COBOL, CoffeeScript, Comma Separated Values, Command Help, commands-builtin-shell-bash, CpuInfo, Crontab, Crystal, CSS, CUE

**D–F** · D, Dart, debsources, Diff, dir, DMD Output, Dockerfile, Dockerfile (with bash), DotENV, Elixir, Elm, Elm Compile Messages, Elm Documentation, Email, Erlang, F#, Fish, Fortran (Fixed Form), Fortran (Modern), Fortran Namelist, fstab

**G–I** · GDScript (Godot Engine), GFortran Build Results, Git Attributes, Git Commit, Git Common, Git Config, Git Ignore, Git Link, Git Log, Git Mailmap, Git Rebase Todo, GLSL, gnuplot, Go, Gomod, Gosum, GraphQL, Graphviz (DOT), Groff/troff, Groovy, group, Haskell, Highlight non-printables, Hosts File, HTML, HTML (ASP), HTML (EEx), HTML (Erlang), HTML (Jinja2), HTML (Rails), HTML (Tcl), HTML (Twig), HTTP Request and Response, Idris, INI

**J–L** · Java, Java Properties, Java Server Page (JSP), Javadoc, JavaScript, JavaScript (Babel), JavaScript (Rails), jcl, Jinja2, JQ, JSON, JSON (Terraform), jsonnet, Julia, Known Hosts, Kotlin, LaTeX, LaTeX Log, Lean 4, Less, Lisp, Literate Haskell, LiveScript, LLVM, log, Lua

**M–O** · Make Output, Makefile, Manpage, Markdown, MATLAB, MediawikerPanel, MediaWiki, MemInfo, MultiMarkdown, NAnt Build File, Navigational Bar SV, Navigational Bar VHDL, nginx, Nim, Ninja, Nix, NSIS, Objective-C, Objective-C++, OCaml, OCamllex, OCamlyacc, Odin, OpenCOBOL, OpenMP (Fortran), orgmode

**P–R** · Pascal, passwd, Perl, PHP, PHP Source, Pipe Separated Values, Plain Text, PowerShell, Private Key, Protocol Buffer, Protocol Buffer (TEXT), Puppet, PureScript, Python, QML, R, R Console, Racket, Rd (R Documentation), Rego, Regular Expression, Regular Expressions (Elixir), Regular Expressions (Javascript), Regular Expressions (PHP), Regular Expressions (Python), Requirements.txt, resolv, reStructuredText, Robot Framework, Ruby, Ruby Haml, Ruby on Rails, Ruby Slim, Rust

**S–T** · Salt State (SLS), Sass, Scala, SCSS, Semi-Colon Separated Values, Separated Values, Shell-Unix-Generic, SML, Solidity, SQL, SQL (Rails), SSH Common, SSH Config, SSH Crypto, SSHD Config, Strace, Stylus, Svelte, Swift, syslog, SystemVerilog, Tab Separated Values, Tcl, Terraform, TestBox, TeX, Textile, Todo.txt, TOML, TypeScript, TypeScriptReact, Typst, Typst Build Results, Typst Code

**U–Z** · Unit Test Report, varlink, Verilog, VHDL, VimHelp, VimL, Vue Component, Vyper, WGSL, x86_64 Assembly, XML, YAML, Zig

</details>

## Run from source

With [Rust and Cargo](https://rustup.rs/) installed, run the following commands in a terminal.

```sh
git clone https://github.com/Carlton2001/MDen.git
cd MDen
cargo run --locked --release -p mden-app -- docs/README.md
```

This opens the documentation in MDen.

## Documentation

- [User guide](docs/README.md) covers editing, rendering, workspace settings, and export.
- [Architecture](docs/architecture.md) describes the Rust workspace and rendering pipeline.
- [Packaging](packaging/README.md) explains how to build the Windows installer and Linux archive and refresh third-party notices.

## License

MDen is licensed under the [GNU General Public License v3.0 only](LICENSE). See the [third-party notices](licenses/dependencies/THIRD-PARTY-NOTICES.md) for Rust dependencies.
