# Mden packages

Standard packages and `cargo run` include the PDF preview and exporter.
Use `cargo build -p mden-app --no-default-features` for the smaller HTML-only variant.

## Third-party licenses

Both packaging commands run the same generator and stop if generation fails.
Install Python 3.9 or later and make `python` (Windows) or `python3` (Linux)
available on PATH. Install cargo-about once with Cargo.

```sh
cargo install cargo-about --version 0.9.2 --locked --features cli
```

From the repository root, refresh the report after changing dependencies.
Use `python3` on Linux.

```sh
python scripts/update-third-party-licenses.py
python scripts/update-third-party-licenses.py --check
```

Commit the report and SHA-256 index in `licenses/dependencies/` together.
The check runs without Cargo or network access and detects changes to the report,
lockfile, workspace manifests, generator, template and license configuration.
Use `--offline` to regenerate from cached sources during development. Release
builds use online generation because crate archives can omit upstream notices.

The report covers all targets and includes build and development dependencies.
It supplements cargo-about with upstream NOTICE, NOTICES, COPYRIGHT and AUTHORS
files. Review new license expressions in `about.toml` when generation fails.
Font, icon, MiTeX and grammar notices ship separately. Update those files
alongside the corresponding assets or grammar packs.

## Linux and Wayland

From the repository root, build an archive for the host architecture.

```sh
sh packaging/linux/package.sh
```

The archive in `target/dist` contains the executable, the desktop entry, the
launcher icons, and the MIME metadata for `.md` and `.markdown`. Extract it into
an installation prefix on the application launcher's path, such as
`$HOME/.local` for a per-user install. The desktop entry registers Mden as a
handler for `text/markdown`.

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
$mdenVersion = (Get-Item .\target\release\mden.exe).VersionInfo.ProductVersion
ISCC "/DMdenVersion=$mdenVersion" packaging\windows\mden.iss
```

The installer in `target\dist` adds a Start menu entry and offers Mden in
Explorer's **Open with** menu for `.md` and `.markdown` files. `.cargo/config.toml`
links the C runtime statically, so the program needs no Visual C++ redistributable.

## Application icons

The title bar and Linux launcher share `assets/icons/mden/mden.svg`. The Linux
launcher also has a 48 px PNG. The Windows executable and installer share
`mden.ico`, which contains seven sizes from 16 to 256 px.

When updating the artwork, regenerate the PNG and ICO with ImageMagick from
the repository root.

```sh
magick -background none assets/icons/mden/mden.svg -strip PNG32:assets/icons/mden/mden-600.png
magick assets/icons/mden/mden-600.png -filter Lanczos -resize 48x48 -strip PNG32:assets/icons/mden/mden-48.png
magick assets/icons/mden/mden-600.png -filter Lanczos -strip -define icon:auto-resize=256,128,64,48,32,24,16 assets/icons/mden/mden.ico
```
