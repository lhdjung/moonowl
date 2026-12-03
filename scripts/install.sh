#!/bin/sh
# Build Moonowl from this checkout and install it as a real app. One command,
# nothing to piece together: pdfium, the release build, the bundle, and the
# install. Windows has scripts/install.ps1.
set -eu
cd "$(dirname "$0")/.."

sh scripts/pdfium.sh
# The version bundle.yml builds with.
command -v cargo-packager >/dev/null 2>&1 || cargo install cargo-packager --version 0.11.8 --locked
command -v cargo-about >/dev/null 2>&1 || cargo install cargo-about --version 0.9.2 --locked --features cli
# The crates' licence notices, which the bundle ships.
mkdir -p licenses
cargo about generate --locked about.hbs -o licenses/rust-crates.txt
cargo build --release -p moonowl

case "$(uname -s)" in
Darwin)
    cargo packager --release --formats app
    rm -rf /Applications/Moonowl.app
    cp -R target/release/Moonowl.app /Applications/
    echo "Installed /Applications/Moonowl.app — open it from Launchpad or Spotlight."
    # Copied rather than downloaded, so it carries no quarantine flag and
    # Gatekeeper does not ask, ad-hoc signature and all.
    ;;
Linux)
    # cargo-packager 0.11 cannot make an .rpm (bundle.yml converts the .deb
    # with alien); off apt, the AppImage runs anywhere.
    # A bundle an earlier version left would be installed beside, or
    # instead of, the one built now, since each carries its version in its name.
    rm -f target/release/*.deb target/release/*.AppImage
    if command -v apt >/dev/null 2>&1; then
        cargo packager --release --formats deb
        sudo apt install -y ./target/release/*.deb
    else
        sh scripts/appimage.sh
        cargo packager --release --formats appimage
        mkdir -p "$HOME/.local/bin"
        # Copied beside its place and then moved into it, since a running
        # AppImage cannot be written over.
        cp target/release/*.AppImage "$HOME/.local/bin/Moonowl.new"
        chmod +x "$HOME/.local/bin/Moonowl.new"
        mv -f "$HOME/.local/bin/Moonowl.new" "$HOME/.local/bin/Moonowl"
        echo "Installed ~/.local/bin/Moonowl — run 'Moonowl' if that is on your PATH."
    fi
    ;;
*) echo "Unknown system $(uname -s) — use scripts/install.ps1 on Windows." >&2; exit 1 ;;
esac
