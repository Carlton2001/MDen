# Mden packages

Use the default Cargo features for a standard release. Add
`--features pdf-export` to the build command to include the embedded Typst exporter.

## Linux and Wayland

From the repository root, build an archive for the host architecture.

```sh
sh packaging/linux/package.sh
```

The archive in `target/dist` contains the executable, the desktop entry, and
the MIME metadata for `.md` and `.markdown`. Extract it into an installation
prefix on the application launcher's path, such as `$HOME/.local` for a per-user
install. The desktop entry registers Mden as a handler for `text/markdown`.

```sh
mkdir -p "$HOME/.local"
tar -xzf target/dist/mden-0.1.0-linux-x86_64.tar.gz -C "$HOME/.local"
update-mime-database "$HOME/.local/share/mime"
update-desktop-database "$HOME/.local/share/applications"
```

## Windows 11 x64

Build the executable from the repository root and compile the installer with
Inno Setup 6.3 or later.

```powershell
cargo build --locked --release -p mden-app
$mdenVersion = & .\target\release\mden.exe --version
ISCC "/DMdenVersion=$mdenVersion" packaging\windows\mden.iss
```

The installer in `target\dist` adds a Start menu entry and offers Mden in
Explorer's **Open with** menu for `.md` and `.markdown` files.
