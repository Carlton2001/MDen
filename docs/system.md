# System integration

Single instance, file watching and configuration, implemented in `mden-app` unless stated otherwise.

## Single instance

Run one primary instance per user and graphical session. A later launch with a file path forwards the open request to the primary instance, which opens the file in a tab. Resolve relative paths against the sender's working directory and preserve native file names during transport.

* **Windows 11.** Use a local named pipe with a name scoped to the user, the Windows session and the desktop, so that `scripts/headless.ps1` never reaches the instance of the user. Restrict access to that logon session.
* **Linux / Wayland.** Use a Unix socket at `$XDG_RUNTIME_DIR/mden-<session>.sock` with a stable key derived from the Wayland display socket. When an `XDG_ACTIVATION_TOKEN` is available, forward it with the open request. Use the existing surface to request `xdg-activation` through GPUI or a Wayland adapter in `mden-app` where supported. The file opens regardless of whether focus is available. See the [Wayland activation protocol](https://github.com/wayland-mirror/wayland-protocols/blob/main/staging/xdg-activation/xdg-activation-v1.xml).
* **Concurrent launch and recovery.** Claim primary ownership atomically within the session. If the primary is still starting, the secondary retries the connection with a timeout. Recover from a stale socket only after confirming ownership is available. Acknowledge accepted requests before the secondary exits.

## Terminal output on Windows

Release builds open no console (`windows_subsystem = "windows"`). Commands such as `--version` or `--export-html`, and startup errors, write to the terminal that started MDen, or to the redirected stream. A window opened from a terminal stays detached from it and survives its closing.

Interactive shells do not wait for such a program. In PowerShell, pipe the command to wait for its output: `mden --version | Out-String`.

## External file watcher

* Watch the current folder recursively with `notify`, including when the folder is inferred from the first file opened. Keep watching the parent directories of open files outside that tree so an atomic replacement of a file preserves its subscription. Skip subfolders the user cannot read and watch the rest of the tree.
* Group events in `300 ms` batches and rebuild the folder index in the background when its contents may have changed. Windows also reports a folder as modified when one of its entries changes: ignore that event, since the entry has its own. After a scan, wait three times its duration before the next one, so that a large folder that keeps changing takes a quarter of a core at most. Opening another folder stops the current scan.
* Recheck the index and open files when the window regains focus to catch missed events. Read the files in the background and leave alone a tab edited, saved, reloaded or closed meanwhile.
* **Clean buffer (`!dirty`):** Reload automatically from disk while preserving the viewport scroll anchor, the caret and the selection. The reload is one edit of the undo history: undoing it brings back the previous text as an unsaved edit.
* **Changes since the last reload.** Compare the reloaded document with the previously displayed text, block by block, ignoring changes of line endings. In Reader, Split's Reader pane and Visual Editing, mark added blocks with a bar in the string color and rewritten blocks with a bar in the theme’s blue `modified` color in the left margin, and removed blocks with a short horizontal rule in the danger color where they disappeared, including when a run of blocks was replaced by fewer blocks. In Source and Split's Source pane, draw the same marks between the line numbers and the text, across every line of the changed blocks, and the removal rule above the line where blocks disappeared. Frontmatter changes mark the metadata block. Further reloads add to the marks, comparing with the text displayed before the first marked reload. Editing the document or **Acknowledge** clears the marks; the reloaded text is unchanged and the marks cannot be shown again.
  * The disk warning and the change navigation float in a notice centered at the bottom of the document pane, above the status bar or the bottom tab strip. The folder panel, the outline and side tabs do not shift it off the document's center. When both are present, the disk warning is the upper row and the change navigation the lower one, separated by a rule. The notice is hidden on the welcome page. To catch the eye, it rises from below with a spring, overshoots its place and settles whenever a group appears or a new reload marks changes, including when a tab with a warning is selected. The warning message also appears in its tooltip.
  * While changes are marked, the notice shows the number of changes with a tooltip giving the reload time. A button after the counter is split horizontally: its upper half, **Previous change**, and its lower half, **Next change**, cycle through the changes, scroll the document to each one, and show its kind and position (`Addition 2 of 3`, `Modification 2 of 3`, `Removal 2 of 3`). The counter uses tabular figures and reserves room for its longest usual label so the commands keep their place while navigating. The dot before the counter takes the color of the change reached, or before navigating, the color shared by every change, otherwise the muted color. **Acknowledge**, a text command whose tooltip says the changes are taken into account and their marks removed, follows the navigation button.
  * A tab reloaded while another tab is displayed shows a hollow accent dot after its title and **Reloaded from disk** in its tooltip until it is selected.
* **Dirty buffer (`dirty`):** Show a danger-colored warning icon after the tab title and the message in its tooltip. The reload notice shows the warning with **Reload** and **Keep my version**. Keeping the user's version allows the next save to overwrite the file.
* **Missing file:** Keep the tab and its text open. Strike through the tab title and outline and tint the tab in the danger color. The reload notice offers **Save As…** to keep the text elsewhere and **Ignore**, after which saving recreates the file. The warning remains until the file reappears or the text is saved.
* **Saving.** Write through a temporary file that replaces the document in one step. On Linux the file keeps its permissions. On Windows it takes the access rights of its folder and loses its named streams, because the call that would keep them briefly leaves no file under that name. A new file gets the usual permissions of the user. When Windows refuses the replacement because another program briefly holds the file, saving tries again for up to 750 ms. A failed auto-save tries again after one second, then every ten seconds, and reports the failure once, at the second attempt. Before writing, compare the file with the last text read or written, also when its name changed only in case or became a link.
* **Unreadable file:** Keep the open text, outline and tint the tab in the danger color, and offer **Try again** and **Ignore** in the reload notice.

## Configuration

User settings live in `session.toml` and are changed from the interface. The session also keeps the window placement, the layout, the open tabs and the drafts of unsaved documents.

* **Saving.** Serialize and write the session in the background one second after a change, gathering the changes made meanwhile, and again when the window closes, so that a crash loses at most the last second. Skip the write when the file already holds the same text. Write through a temporary file replaced in one step, and retry the replacement for a moment when another program, such as an antivirus, briefly holds the file. A write never replaces a more recent one. A failed background write is retried with the next change and reported when the window closes.
* **Recovery.** Accept a leading byte order mark. When some entries cannot be read, restore the others with defaults for the unreadable ones, keeping the readable elements of a list, such as the tabs that can be reopened. When the file is not TOML, start with a fresh session. In both cases, copy the file as found to `session.toml.invalid` before the next write replaces it, and show the unreadable entries or the parsing error with the copy's path. When the file cannot be read from the disk or copied, report the error, leave the file untouched and do not save the session until the next launch.

`config.toml`, in `$XDG_CONFIG_HOME/mden/` (or `~/.config/mden/`) on Linux and `%APPDATA%\mden\` on Windows, currently holds a single optional setting, read with or without a leading byte order mark:

```toml
[editor]
assets_dir = "assets" # Relative folder, inside the document's folder, for pasted and dropped images
```
