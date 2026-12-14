# Roadmap

Planned work and known gaps. Move an item into [docs/](docs/README.md) once it ships.

## Features

* **Find and replace.** `Ctrl+F` / `Ctrl+H` bar with literal or regular-expression search, case sensitivity and whole-word options, across the source including source-only text such as reference definitions.
* **Zoom.** `Ctrl++` / `Ctrl+-` / `Ctrl+0` to scale the editor and reader text.
* **Zen mode.** `F11` hides the status bar and chrome.
* **Configuration.** Only `[editor] assets_dir` is read from `config.toml` today. Candidates: default view mode, editor and reader fonts, sizes and line heights, tab size, line numbers.
* **Themes.** Load additional TOML themes, such as sepia.

## Verification

* Automated benchmarks for the performance targets in [docs/architecture.md](docs/architecture.md#performance-targets).
* Release checks on Windows 11 and native Wayland: title bar dragging at minimum width, single-instance forwarding (relative paths, concurrent launches, relaunch after a crash, activation tokens), packaging icons and file associations.
