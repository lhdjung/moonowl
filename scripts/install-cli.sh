#!/bin/sh
# Build the command-line tool and install it as `moonowl` in ~/.local/bin,
# with pdfium in ~/.local/lib/Moonowl, since the tool looks for pdfium in
# ../lib/Moonowl, counted from its own folder. It is built as `moonowl-cli`,
# because it shares the target folder with the app's `Moonowl`, and macOS
# does not tell the two names apart. Windows has scripts/install-cli.ps1.
set -eu
cd "$(dirname "$0")/.."

sh scripts/pdfium.sh
cargo build --release -p moonowl-cli

case "$(uname -s)" in
Darwin) library=libpdfium.dylib ;;
Linux) library=libpdfium.so ;;
*) echo "Unknown system $(uname -s): this script is for macOS and Linux." >&2; exit 1 ;;
esac

# Each file is copied beside its place and then moved into it. macOS kills a
# program whose signed file was written over in place, and a library in use
# would change under the program using it.
put() {
    cp "$1" "$2.new"
    mv -f "$2.new" "$2"
}
mkdir -p "$HOME/.local/bin" "$HOME/.local/lib/Moonowl"
put target/release/moonowl-cli "$HOME/.local/bin/moonowl"
put "pdfium/lib/$library" "$HOME/.local/lib/Moonowl/$library"
echo "Installed ~/.local/bin/moonowl — run 'moonowl' if ~/.local/bin is on your PATH."
