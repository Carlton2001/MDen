#!/bin/sh
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

python3 scripts/update-third-party-licenses.py
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}"
cargo build --locked --release -p mden-app "$@"
binary="$CARGO_TARGET_DIR/release/mden"
version=$("$binary" --version)
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT

install -Dm755 "$binary" "$stage/bin/mden"
install -Dm644 packaging/linux/mden.desktop "$stage/share/applications/mden.desktop"
install -Dm644 assets/icons/mden/mden.svg "$stage/share/icons/hicolor/scalable/apps/mden.svg"
install -Dm644 assets/icons/mden/mden-48.png "$stage/share/icons/hicolor/48x48/apps/mden.png"
install -Dm644 packaging/linux/mden-markdown.xml "$stage/share/mime/packages/mden-markdown.xml"
install -Dm644 LICENSE "$stage/share/licenses/mden/LICENSE"
install -Dm644 licenses/dependencies/THIRD-PARTY-NOTICES.md "$stage/share/licenses/mden/THIRD-PARTY-NOTICES.md"
install -Dm644 assets/fonts/inter/OFL.txt "$stage/share/licenses/mden/Inter-OFL.txt"
install -Dm644 assets/fonts/jetbrains-mono/OFL.txt "$stage/share/licenses/mden/JetBrainsMono-OFL.txt"
install -Dm644 assets/fonts/newcm/GUST-FONT-LICENSE.txt "$stage/share/licenses/mden/NewComputerModern-GUST-FONT-LICENSE.txt"
install -Dm644 assets/math/mitex/LICENSE "$stage/share/licenses/mden/MiTeX-LICENSE.txt"
install -Dm644 assets/icons/lucide/LICENSE "$stage/share/licenses/mden/Lucide-LICENSE.txt"
install -Dm644 crates/mden-syntax/notices/*.txt crates/mden-syntax/notices/two-face-NOTICES.md -t "$stage/share/licenses/mden/"
mkdir -p target/dist
archive="target/dist/mden-$version-linux-$(uname -m).tar.gz"
tar -czf "$archive" -C "$stage" bin share
printf '%s\n' "$archive"
