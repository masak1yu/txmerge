#!/bin/sh
# txmerge installer (Linux x86_64 / macOS Apple silicon)
#
#   curl -fsSL https://raw.githubusercontent.com/masak1yu/txmerge/main/scripts/install.sh | sh
#
# Downloads the latest release from GitHub, checks its SHA-256, and writes
#   ~/.local/share/txmerge/    the binary, README and licenses
#   ~/.local/bin/txmerge       a symlink to the binary
# No root needed. Run it again to update, or use `txmerge --update`.
#
#   TXMERGE_INSTALL_DIR   replaces ~/.local/share/txmerge
#   TXMERGE_BIN_DIR       replaces ~/.local/bin

set -eu

REPO_URL=https://github.com/masak1yu/txmerge

say() { printf '%s\n' "$*"; }
die() {
    printf 'error: %s\n' "$*" >&2
    exit 1
}

fetch() {
    curl -fsSL --proto '=https' --proto-redir '=https' --connect-timeout 10 -o "$2" "$1" ||
        die "could not download $1"
}

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1"
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1"
    else
        die "sha256sum or shasum is required to verify the download"
    fi | cut -d ' ' -f 1
}

package_name() {
    os=$(uname -s)
    arch=$(uname -m)
    # Rosetta 上のシェルは x86_64 と名乗る
    if [ "$os" = Darwin ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null)" = 1 ]; then
        arch=arm64
    fi
    case "$os/$arch" in
        Linux/x86_64 | Linux/amd64) say txmerge-linux-x86_64.tar.gz ;;
        Darwin/arm64) say txmerge-macos-aarch64.tar.gz ;;
        *) die "no prebuilt binary for $os/$arch. See $REPO_URL#installation" ;;
    esac
}

is_txmerge() {
    case $("$1" --version </dev/null 2>/dev/null) in
        "txmerge "*) return 0 ;;
        *) return 1 ;;
    esac
}

# 関係のないファイルを上書きしないように、ダウンロードの前に確かめる
check_destination() {
    for dir in "$install_dir" "$bin_dir"; do
        case $dir in
            /*) ;;
            *) die "an absolute path is required: $dir" ;;
        esac
    done
    [ "$install_dir" != "$bin_dir" ] ||
        die "TXMERGE_INSTALL_DIR and TXMERGE_BIN_DIR must be different"
    if [ -e "$install_dir" ] && [ ! -f "$install_dir/txmerge" ] &&
        [ -n "$(ls -A "$install_dir")" ]; then
        die "$install_dir is not empty and is not a txmerge install. Set TXMERGE_INSTALL_DIR to another directory"
    fi
    if [ -d "$link" ]; then
        die "$link is a directory"
    fi
    if [ -e "$link" ] && ! is_txmerge "$link"; then
        die "$link exists and is not txmerge. Remove it or set TXMERGE_BIN_DIR"
    fi
}

# 途中で切れたスクリプトが半端に動かないように、最後の行でまとめて呼ぶ
main() {
    [ -n "${HOME:-}" ] || die "HOME is not set"
    for command in curl tar uname mktemp cut; do
        command -v "$command" >/dev/null 2>&1 || die "$command is required"
    done

    install_dir=${TXMERGE_INSTALL_DIR:-$HOME/.local/share/txmerge}
    bin_dir=${TXMERGE_BIN_DIR:-$HOME/.local/bin}
    install_dir=${install_dir%/}
    bin_dir=${bin_dir%/}
    link=$bin_dir/txmerge
    package=$(package_name)
    check_destination

    work=$(mktemp -d)
    staged=
    trap 'rm -rf "$work" ${staged:+"$staged"}' EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM

    # latest のまま 2 回取ると、間に公開があったとき別の版の SHA-256 と比べてしまう
    latest=$(curl -fsSL --proto '=https' --proto-redir '=https' --connect-timeout 10 \
        -o /dev/null -w '%{url_effective}' "$REPO_URL/releases/latest") ||
        die "could not reach $REPO_URL"
    version=${latest##*/v}
    case $version in
        *[!0-9.]* | '') die "could not find the latest version" ;;
    esac

    say "Downloading txmerge $version..."
    url=$REPO_URL/releases/download/v$version/$package
    fetch "$url" "$work/$package"
    fetch "$url.sha256" "$work/$package.sha256"
    expected=$(cut -d ' ' -f 1 "$work/$package.sha256")
    actual=$(sha256_of "$work/$package")
    [ -n "$actual" ] && [ "$expected" = "$actual" ] ||
        die "SHA-256 mismatch for $package"

    mkdir "$work/files"
    tar -xzf "$work/$package" -C "$work/files" || die "could not unpack $package"
    found=$("$work/files/txmerge" --version </dev/null) || die "the downloaded binary does not start"
    [ "$found" = "txmerge $version" ] || die "unexpected version: $found"

    mkdir -p "$install_dir" "$bin_dir"
    # 直接上書きしない: 途中で止まると、起動できないファイルが残る
    staged=$(mktemp -d "$install_dir/.install-XXXXXX")
    for file in LICENSE README.md THIRD-PARTY-LICENSES.txt txmerge; do
        cp "$work/files/$file" "$staged/$file"
        mv -f "$staged/$file" "$install_dir/$file"
    done
    ln -s "$install_dir/txmerge" "$staged/link"
    mv -f "$staged/link" "$link"

    say "Installed txmerge $version"
    say "  $install_dir/txmerge"
    say "  $link -> $install_dir/txmerge"
    case ":$PATH:" in
        *":$bin_dir:"*)
            hash -r 2>/dev/null || :
            active=$(command -v txmerge || :)
            if [ -n "$active" ] && [ "$active" != "$link" ]; then
                say "note: $active comes first in your PATH and will be used instead"
            fi
            ;;
        *)
            say "note: $bin_dir is not in your PATH. Add this to your shell profile:"
            say "  export PATH=\"$bin_dir:\$PATH\""
            ;;
    esac
    say "Update later with: txmerge --update"
}

main "$@"
