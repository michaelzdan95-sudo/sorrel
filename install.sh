#!/bin/sh
# Install Sorrel on macOS or Linux:
#
#   curl -fsSL https://raw.githubusercontent.com/michaelzdan95-sudo/sorrel/main/install.sh | sh
#
# It downloads the `sorrel` program for your computer from the latest GitHub
# release, checks it, puts it in ~/.sorrel/bin, and adds that folder to your
# PATH. Settings, all optional:
#
#   SORREL_VERSION=v0.1.0       a particular release instead of the latest
#   SORREL_HOME=/some/folder    install into /some/folder/bin instead of ~/.sorrel/bin
#   SORREL_NO_MODIFY_PATH=1     don't change your shell's startup files
#
# To uninstall, delete ~/.sorrel and the line this script added to your
# shell's startup file (it says "# Sorrel").
set -eu

REPO="michaelzdan95-sudo/sorrel"
VERSION="${SORREL_VERSION:-latest}"
HOME_DIR="${SORREL_HOME:-$HOME/.sorrel}"
BIN_DIR="$HOME_DIR/bin"

say() { printf '%s\n' "$*"; }
fail() { printf 'error: %s\n' "$*" >&2; exit 1; }

# Which build fits this computer.
os=$(uname -s)
arch=$(uname -m)
case "$os" in
    Linux) os_part="unknown-linux-musl" ;;
    Darwin) os_part="apple-darwin" ;;
    MINGW* | MSYS* | CYGWIN*) fail "on Windows, run this in PowerShell instead: irm https://raw.githubusercontent.com/$REPO/main/install.ps1 | iex" ;;
    *) fail "there's no ready-made Sorrel for $os yet; build it from source with Rust: cargo install --git https://github.com/$REPO" ;;
esac
case "$arch" in
    x86_64 | amd64) arch_part="x86_64" ;;
    arm64 | aarch64) arch_part="aarch64" ;;
    *) fail "there's no ready-made Sorrel for $arch processors yet; build it from source with Rust: cargo install --git https://github.com/$REPO" ;;
esac
# A Mac with Apple silicon can report x86_64 when the shell runs under Rosetta.
if [ "$os" = Darwin ] && [ "$arch_part" = x86_64 ] && [ "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" = 1 ]; then
    arch_part="aarch64"
fi
target="$arch_part-$os_part"
file="sorrel-$target.tar.gz"

if [ -n "${SORREL_DOWNLOAD_BASE:-}" ]; then
    base="$SORREL_DOWNLOAD_BASE"
elif [ "$VERSION" = latest ]; then
    base="https://github.com/$REPO/releases/latest/download"
else
    base="https://github.com/$REPO/releases/download/$VERSION"
fi

download() {
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL "$1" -o "$2"
    elif command -v wget >/dev/null 2>&1; then
        wget -q "$1" -O "$2"
    else
        fail "this needs curl or wget to download Sorrel"
    fi
}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

say "Downloading Sorrel ($target)..."
download "$base/$file" "$tmp/$file" || fail "couldn't download $base/$file"
download "$base/$file.sha256" "$tmp/$file.sha256" || fail "couldn't download the checksum for $file"

# Check the download is complete and unchanged.
want=$(tr -d ' \r\n' < "$tmp/$file.sha256")
if command -v sha256sum >/dev/null 2>&1; then
    got=$(sha256sum "$tmp/$file" | cut -d' ' -f1)
elif command -v shasum >/dev/null 2>&1; then
    got=$(shasum -a 256 "$tmp/$file" | cut -d' ' -f1)
else
    fail "this needs sha256sum or shasum to check the download"
fi
[ "$want" = "$got" ] || fail "the download is damaged (its checksum doesn't match); try again"

tar xzf "$tmp/$file" -C "$tmp"
mkdir -p "$BIN_DIR"
mv "$tmp/sorrel-$target/sorrel" "$BIN_DIR/sorrel"
chmod +x "$BIN_DIR/sorrel"
say "Installed $("$BIN_DIR/sorrel" --version) to $BIN_DIR/sorrel"

# Put it on the PATH.
case ":$PATH:" in
    *":$BIN_DIR:"*)
        say ""
        say "Done! Try it: sorrel help"
        exit 0
        ;;
esac
if [ "${SORREL_NO_MODIFY_PATH:-}" = 1 ]; then
    say ""
    say "Add $BIN_DIR to your PATH to run sorrel by name."
    exit 0
fi
line="export PATH=\"$BIN_DIR:\$PATH\"  # Sorrel"
added=""
for rc in "$HOME/.zshrc" "$HOME/.bashrc" "$HOME/.bash_profile" "$HOME/.profile"; do
    # Only files that exist, except .profile, which every login shell reads.
    if [ -f "$rc" ] || [ "$rc" = "$HOME/.profile" ]; then
        if ! grep -qs "# Sorrel" "$rc"; then
            printf '\n%s\n' "$line" >> "$rc"
            added="$added $rc"
        fi
    fi
done
fish_conf="$HOME/.config/fish/conf.d"
if [ -d "$HOME/.config/fish" ]; then
    mkdir -p "$fish_conf"
    printf 'fish_add_path "%s"  # Sorrel\n' "$BIN_DIR" > "$fish_conf/sorrel.fish"
    added="$added $fish_conf/sorrel.fish"
fi
say ""
[ -n "$added" ] && say "Added $BIN_DIR to your PATH in:$added"
say "Done! Open a new terminal, then try: sorrel help"
say "(Or, in this terminal: export PATH=\"$BIN_DIR:\$PATH\")"
