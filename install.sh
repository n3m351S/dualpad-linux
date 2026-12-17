#!/usr/bin/env sh
set -eu
cd "$(dirname "$0")"
cargo build --release
install -Dm755 target/release/dualpad-linux "$HOME/.local/bin/dualpad-linux"
install -Dm644 io.github.craftanything.DualPad.desktop "$HOME/.local/share/applications/io.github.craftanything.DualPad.desktop"
install -Dm644 io.github.craftanything.DualPad.svg "$HOME/.local/share/icons/hicolor/scalable/apps/io.github.craftanything.DualPad.svg"
printf 'DualPad instalado em ~/.local/bin e no menu de aplicativos.\n'
