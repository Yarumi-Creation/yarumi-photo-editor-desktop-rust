#!/bin/sh
# Installs Yarumi Photo for the current user on Linux x86_64 (no root):
#   curl -fsSL https://raw.githubusercontent.com/Yarumi-Creation/yarumi-photo-editor-desktop-rust/main/install.sh | sh
# Options go to the installer: ... | sh -s -- --dir ~/apps/yarumi-photo
# YARUMI_VERSION=0.2.0 picks a version; the default is the latest release.
set -eu

fail() {
    echo "yarumi-photo: $*" >&2
    exit 1
}

# Yarumi's "Update now" runs this same script with YARUMI_UPDATE_PID and YARUMI_UPDATE_DIR set.
# In a function, so a download that is cut off runs nothing.
main() {
    repo="${YARUMI_REPO_URL:-https://github.com/Yarumi-Creation/yarumi-photo-editor-desktop-rust}"
    update="${YARUMI_UPDATE_PID:-}"
    [ -z "$update" ] || exec 2>&1 # Yarumi shows the last line when something fails
    [ "$(uname -s)-$(uname -m)" = Linux-x86_64 ] || fail "only Linux x86_64 is supported here"
    for tool in curl tar gzip sha256sum; do
        command -v "$tool" >/dev/null || fail "$tool is needed"
    done

    version="${YARUMI_VERSION:-}"
    if [ -z "$version" ]; then
        # /releases/latest redirects to /releases/tag/v<version>.
        latest="$(curl -fsSL -o /dev/null -w '%{url_effective}' "$repo/releases/latest")"
        version="${latest##*/}"
    fi
    version="${version#v}"
    name="yarumi-photo-$version-linux-x86_64"

    tmp="$(mktemp -d)"
    trap 'rm -rf "$tmp"' EXIT
    trap 'exit 1' HUP INT TERM
    cd "$tmp"
    echo "Downloading Yarumi Photo $version..."
    curl -fsSLO "$repo/releases/download/v$version/SHA256SUMS" || fail "no release $version"
    curl -fL --progress-bar -O "$repo/releases/download/v$version/$name.tar.gz"
    grep " $name.tar.gz\$" SHA256SUMS > sum || fail "no checksum for $name.tar.gz"
    sha256sum -c sum >/dev/null || fail "the download is damaged (wrong checksum)"
    tar -xzf "$name.tar.gz"
    cd "$OLDPWD"
    if [ -z "$update" ]; then
        "$tmp/$name/bin/yarumi-photo-install" -y "$@"
        return
    fi

    # Yarumi answers "go" when the user restarts it; if it closes without that, nothing is installed.
    echo ready
    read -r answer || exit 1
    [ "$answer" = go ] || exit 1
    n=0
    while kill -0 "$update" 2>/dev/null && [ $n -lt 60 ]; do
        sleep 1
        n=$((n + 1))
    done
    if ! log="$("$tmp/$name/bin/yarumi-photo-install" --update --dir "$YARUMI_UPDATE_DIR" 2>&1)"; then
        YARUMI_UPDATE_FAILED="$(printf '%s\n' "$log" | tail -n 1 | sed 's/.*yarumi-photo-install: //')"
        export YARUMI_UPDATE_FAILED
    fi
    cd "$HOME"
    rm -rf "$tmp"
    exec "$YARUMI_UPDATE_DIR/bin/yarumi-photo" </dev/null >/dev/null 2>&1
}

main "$@"
