#!/bin/sh
# install.sh のテスト。curl を偽物に差し替えるので、GitHub には接続しない。
#   sh scripts/test-install.sh
set -eu

script=$(cd "$(dirname "$0")" && pwd)/install.sh
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
failed=0

# 版 $1 を配る偽の GitHub を $root/release に作る
release() {
    rm -rf "$root/release" "$root/files"
    mkdir -p "$root/release" "$root/files"
    printf '#!/bin/sh\necho "txmerge %s"\n' "${2:-$1}" >"$root/files/txmerge"
    chmod 755 "$root/files/txmerge"
    for file in LICENSE README.md THIRD-PARTY-LICENSES.txt; do
        echo "$file $1" >"$root/files/$file"
    done
    for name in txmerge-linux-x86_64.tar.gz txmerge-macos-aarch64.tar.gz; do
        tar -czf "$root/release/$name" -C "$root/files" \
            txmerge LICENSE README.md THIRD-PARTY-LICENSES.txt
        (cd "$root/release" && { sha256sum "$name" 2>/dev/null || shasum -a 256 "$name"; } >"$name.sha256")
    done
    echo "$1" >"$root/version"
}

mkdir "$root/bin"
cat >"$root/bin/curl" <<'EOF'
#!/bin/sh
out=
while [ $# -gt 1 ]; do
    [ "$1" = -o ] && out=$2
    shift
done
base=https://github.com/masak1yu/txmerge/releases
version=$(cat "$FAKE/version")
case $1 in
    "$base/latest") printf '%s' "$base/tag/v$version" ;;
    "$base/download/v$version/"*) cp "$FAKE/release/${1##*/}" "$out" 2>/dev/null || exit 22 ;;
    *) exit 22 ;;
esac
EOF
chmod 755 "$root/bin/curl"

# 新しい HOME で始める
start() {
    name=$1
    home="$root/home dir"
    rm -rf "$home"
    mkdir "$home"
    data=$home/.local/share/txmerge
    link=$home/.local/bin/txmerge
}

# install [VAR=value...]
install() {
    env -u TXMERGE_INSTALL_DIR -u TXMERGE_BIN_DIR \
        HOME="$home" FAKE="$root" PATH="$root/bin:/usr/bin:/bin:/usr/sbin:/sbin" "$@" \
        sh "$script" >"$root/log" 2>&1
}

check() {
    if ! eval "$1"; then
        echo "FAILED: $name: $1"
        sed 's/^/    /' "$root/log"
        failed=1
    fi
}

# What: 既定の場所に入り、リンクから起動できる。余分なファイルは残らない
release 1.2.3
start "fresh install"
check 'install'
check '[ "$("$link")" = "txmerge 1.2.3" ]'
check '[ -L "$link" ] && [ "$(readlink "$link")" = "$data/txmerge" ]'
check '[ "$(ls -A "$data" | wc -l)" -eq 4 ] && [ "$(ls -A "$home/.local/bin" | wc -l)" -eq 1 ]'
check 'grep -q "is not in your PATH" "$root/log"'

# What: もう一度動かすと新しい版になる
name="update"
release 1.10.0
check 'install'
check '[ "$("$link")" = "txmerge 1.10.0" ] && grep -q 1.10.0 "$data/README.md"'
check '[ "$(ls -A "$data" | wc -l)" -eq 4 ]'

# What: 途中で失敗しても、入っている版は変わらない
name="bad checksum"
release 2.0.0
for file in "$root"/release/*.sha256; do echo "0000  x" >"$file"; done
check '! install'
check 'grep -q "SHA-256 mismatch" "$root/log"'
check '[ "$("$link")" = "txmerge 1.10.0" ]'

name="missing checksum"
rm "$root"/release/*.sha256
check '! install'
check '[ "$("$link")" = "txmerge 1.10.0" ]'

name="wrong version in the package"
release 2.0.0 1.9.9
check '! install'
check '[ "$("$link")" = "txmerge 1.10.0" ]'

# What: 以前の手順で置いた txmerge の実体は、リンクに置き換える
release 1.2.3
start "replace a plain binary"
mkdir -p "$home/.local/bin"
printf '#!/bin/sh\necho "txmerge 0.9.0"\n' >"$link"
chmod 755 "$link"
check 'install'
check '[ -L "$link" ] && [ "$("$link")" = "txmerge 1.2.3" ]'

# What: txmerge でないファイルやフォルダには触れない
start "unrelated file"
mkdir -p "$home/.local/bin"
echo mine >"$link"
check '! install'
check '[ "$(cat "$link")" = mine ] && [ ! -e "$data" ]'

start "unrelated directory"
mkdir -p "$home/docs"
echo mine >"$home/docs/README.md"
check '! install TXMERGE_INSTALL_DIR="$home/docs"'
check '[ "$(cat "$home/docs/README.md")" = mine ] && [ ! -e "$link" ]'

# What: 場所を変えられる。相対パスと、同じ場所の指定は断る
start "custom directories"
check 'install TXMERGE_INSTALL_DIR="$home/a/" TXMERGE_BIN_DIR="$home/b/"'
check '[ "$("$home/b/txmerge")" = "txmerge 1.2.3" ] && [ -f "$home/a/LICENSE" ] && [ ! -e "$home/.local" ]'
check '! install TXMERGE_INSTALL_DIR=relative'
check '! install TXMERGE_INSTALL_DIR="$home/c" TXMERGE_BIN_DIR="$home/c"'

# What: 途中で切れたスクリプトは何もしない
start "truncated script"
sed '$d' "$script" >"$root/truncated.sh"
script_backup=$script
script=$root/truncated.sh
check 'install'
check '[ ! -e "$home/.local" ]'
script=$script_backup

# What: 配布していない環境では、何も書かずに終わる
start "unsupported platform"
printf '#!/bin/sh\n[ "$1" = -s ] && echo Linux || echo riscv64\n' >"$root/bin/uname"
chmod 755 "$root/bin/uname"
check '! install'
check 'grep -q "no prebuilt binary" "$root/log" && [ ! -e "$home/.local" ]'

[ "$failed" -eq 0 ] && echo "ok"
exit "$failed"
