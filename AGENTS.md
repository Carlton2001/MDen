# MDen

## Documentation

- Keep [docs/](docs/README.md) up to date whenever behavior, the interface, or settings change. Update the file for the relevant area.
- Track planned features and known gaps in the local `ROADMAP.md` file. Move entries to `docs/` once the work ships.
- Record permanent repository conventions here as they are established.

## Interface

- Bundle Inter for the interface and rendered Markdown text, and JetBrains Mono for code and source editing. Include both licenses in distributions.
- Use `BAR_HEIGHT` (2.25 rem) for the title bar, status bar, tabs, tab bar, Markdown toolbar, and search bar rows. Use `Icon::bar_button` for full-height controls with 1 rem icons in these bars.
- Use official [Lucide](https://lucide.dev/icons/) SVGs for command icons. Store them in `assets/icons/lucide/` and declare them in `crates/mden-ui/src/icons.rs`.
- Use the MDen logo for the title bar and the application's system icons. Display the title bar logo at 1.25 rem. Keep variants in `assets/icons/mden/`.
- Give icon-only commands a tooltip and include the Lucide license in distributions.
- Add interface labels to the Fluent catalogs in `locales/fr.ftl` and `locales/en.ftl`. Resolve them at render time.
- Display workspace errors in a modal dialog with a localized title and error details.
- Use the default cursor for commands, the text cursor for the editor and selectable rendered text, and resize cursors for splitters.
- Build context menus with `menu::context_menu` and `MenuItem` in `crates/mden-ui/src/menu.rs`. Tailor commands to the view, show only commands that can run, and give each a Lucide icon. Put variable-length lists of choices, such as system languages, in a submenu (`MenuItem::submenu`) to keep the menu short. Submenus can contain other submenus.
- Show existing keyboard shortcuts in muted text to the right of the tooltip label.
- Center each tooltip below its parent control. Place it above the control if it touches the bottom edge of the window. Hide tooltips while a context menu is open.
- Route text changes through the editor and `Document` transactions to preserve undo history and line endings.

## Verification

- Run `cargo fmt --all` before each commit.
- For Rust changes, run `cargo fmt --all -- --check`, `cargo check --workspace`, `cargo test --workspace`, and `cargo clippy --workspace -- -D warnings`.
- After changes that may affect performance (startup, parsing, rendering, dependencies), run `powershell -File scripts/perf.ps1` and fix or justify any regressions. Record a new baseline with `-Update` only after an improvement or a justified regression. Commit it with the change.
- Oxyde builds a copy of `crates/mden-syntax`. After a commit that changes this crate, run `pwsh -File scripts/sync-mden-syntax.ps1` in the neighboring Oxyde repository (`../Oxyde FM`), run its syntax highlighting tests (`cargo test --offline --bin oxyde syntax`), and commit the copy there.
- During development, run `cargo check` followed by filtered tests for the affected crate only (`cargo test -p <crate> <filter>`). Run `cargo test --workspace` just once before the final commit.
- For GPUI interactions, run the relevant tests with `--ignored` outside the user's desktop session. Use headless Mutter on Linux (`scripts/headless.sh cargo test -p mden-ui <filter> -- --ignored`) or a separate Win32 desktop on Windows (`powershell -File scripts/headless.ps1 cargo test -p mden-ui <filter> -- --ignored`). Launch the application there for visual checks too.
- In these tests, allow a one-pixel tolerance when comparing positions because fractional display scaling rounds layout coordinates to physical pixels.
- Wait for or draw a frame between synthetic events that depend on the displayed state. Whether a frame is drawn between events depends on the compositor.
