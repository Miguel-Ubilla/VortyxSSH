#!/bin/sh
# Installer for the Vortyx SSH desktop app.
# How to run: curl -fsSL https://raw.githubusercontent.com/Miguel-Ubilla/VortyxSSH/main/install.sh | sh

set -eu

readonly SLUG="Miguel-Ubilla/VortyxSSH"
readonly PRODUCT="Vortyx SSH"
readonly ASSET_PREFIX="vortyx-desktop"
readonly LAUNCHER="vortyx-desktop"

# --- helpers for output -----------------------------------------------------

if [ -t 1 ]; then
    C_INFO='\033[0;34m'; C_OK='\033[0;32m'; C_WARN='\033[1;33m'; C_ERR='\033[0;31m'; C_OFF='\033[0m'
else
    C_INFO=''; C_OK=''; C_WARN=''; C_ERR=''; C_OFF=''
fi

say()  { printf "${C_INFO}[info]${C_OFF} %s\n" "$1"; }
ok()   { printf "${C_OK}[ ok ]${C_OFF} %s\n" "$1"; }
warn() { printf "${C_WARN}[warn]${C_OFF} %s\n" "$1"; }
die()  { printf "${C_ERR}[fail]${C_OFF} %s\n" "$1" >&2; exit 1; }

have() { command -v "$1" >/dev/null 2>&1; }

# --- networking -------------------------------------------------------------

# fetch <url> [destination]: writes to stdout if no destination is provided.
fetch() {
    if have curl; then
        if [ $# -ge 2 ]; then curl -fsSL "$1" -o "$2"; else curl -fsSL "$1"; fi
    elif have wget; then
        if [ $# -ge 2 ]; then wget -qO "$2" "$1"; else wget -qO- "$1"; fi
    else
        die "curl or wget is required"
    fi
}

# --- detecting the platform -------------------------------------------------

detect_host() {
    host_os=$(uname -s)
    host_arch=$(uname -m)

    case "$host_os" in
        Linux*)               family="linux" ;;
        Darwin*)              family="macos" ;;
        MINGW* | MSYS* | CYGWIN*) family="windows" ;;
        *) die "unsupported operating system: $host_os" ;;
    esac

    case "$host_arch" in
        x86_64 | amd64)  arch="x86_64" ;;
        aarch64 | arm64) arch="aarch64" ;;
        *) die "unsupported architecture: $host_arch" ;;
    esac

    case "$family-$arch" in
        linux-x86_64 | windows-x86_64 | macos-x86_64 | macos-aarch64) ;;
        *) die "no desktop build is published for $family on $arch" ;;
    esac

    say "Host: $family / $arch"
}

latest_tag() {
    say "Looking up the latest release..."
    # Anchor the match on the tag_name field: with compact JSON, a greedy match would
    # otherwise grab the last quoted string on the line.
    tag=$(fetch "https://api.github.com/repos/$SLUG/releases/latest" \
        | tr ',' '\n' \
        | sed -n 's/.*"tag_name":[[:space:]]*"\([^"]*\)".*/\1/p' \
        | head -n 1)
    [ -n "$tag" ] || die "could not read the latest release tag"
    say "Latest release: $tag"
}

# --- fetching files ---------------------------------------------------------

# pull_asset <file-name>: downloads into $workdir, checks it against SHA256SUMS and
# assigns $asset_file.
pull_asset() {
    asset_name="$1"
    asset_file="$workdir/$asset_name"
    release_base="https://github.com/$SLUG/releases/download/$tag"

    say "Downloading $asset_name..."
    fetch "$release_base/$asset_name" "$asset_file" || { warn "download failed: $asset_name"; return 1; }

    if have sha256sum; then
        verify="sha256sum -c -"
    elif have shasum; then
        verify="shasum -a 256 -c -"
    else
        warn "no sha256 tool found; skipping verification"
        return 0
    fi

    if fetch "$release_base/SHA256SUMS" "$workdir/SHA256SUMS" 2>/dev/null; then
        (cd "$workdir" && grep " ${asset_name}\$" SHA256SUMS | $verify >/dev/null) \
            || { warn "checksum mismatch for $asset_name"; return 1; }
        ok "Checksum verified"
    else
        warn "SHA256SUMS unavailable; skipping verification"
    fi
}

# --- installers for each platform -------------------------------------------

install_macos() {
    pull_asset "${ASSET_PREFIX}-${arch}-apple-darwin.dmg" || return 1
    say "Mounting the disk image..."
    # hdiutil emits rows separated by tabs; a volume name already in use gets mounted as
    # "<name> 1", so pick the final /Volumes/ field rather than splitting on spaces.
    attach_log=$(hdiutil attach -nobrowse -readonly "$asset_file" 2>/dev/null || true)
    volume=$(printf '%s\n' "$attach_log" | awk -F'\t' '$NF ~ /^\/Volumes\//{v=$NF} END{print v}')
    if [ -z "$volume" ]; then
        orphan=$(printf '%s\n' "$attach_log" | awk '/^\/dev\//{d=$1} END{print d}')
        [ -z "$orphan" ] || hdiutil detach "$orphan" >/dev/null 2>&1 || true
        warn "could not mount the disk image"
        return 1
    fi

    bundle=$(find "$volume" -maxdepth 1 -name '*.app' | head -n 1 || true)
    if [ -z "$bundle" ]; then
        hdiutil detach "$volume" >/dev/null 2>&1 || true
        warn "no .app bundle inside the disk image"
        return 1
    fi

    bundle_name=$(basename "$bundle")
    say "Copying $bundle_name to /Applications..."
    copy_failed=0
    if [ -w /Applications ]; then
        rm -rf "/Applications/$bundle_name"
        cp -R "$bundle" /Applications/ || copy_failed=1
    else
        warn "/Applications needs elevated privileges"
        sudo rm -rf "/Applications/$bundle_name"
        sudo cp -R "$bundle" /Applications/ || copy_failed=1
    fi
    hdiutil detach "$volume" >/dev/null 2>&1 || true
    [ "$copy_failed" = 0 ] || { warn "copy to /Applications failed"; return 1; }

    xattr -dr com.apple.quarantine "/Applications/$bundle_name" 2>/dev/null || true
    ok "$bundle_name installed. Open it from Launchpad."
}

# An AppImage that an older run left behind continues to shadow the native package,
# since /usr/local/bin precedes /usr/bin in the default PATH.
remove_stale_appimage() {
    sudo rm -f "/usr/local/bin/$LAUNCHER" 2>/dev/null || true
    rm -f "$HOME/.local/share/applications/$LAUNCHER.desktop" \
          "$HOME/.local/share/icons/$LAUNCHER.png" 2>/dev/null || true
}

install_linux_rpm() {
    have rpm && have dnf || return 2
    pull_asset "${ASSET_PREFIX}-${arch}.rpm" || return 1
    say "Installing the .rpm package..."
    sudo dnf install -y "$asset_file" || return 1
    remove_stale_appimage
}

install_linux_deb() {
    have dpkg && have apt-get || return 2
    pull_asset "${ASSET_PREFIX}-${arch}.deb" || return 1
    say "Installing the .deb package..."
    sudo dpkg -i "$asset_file" || sudo apt-get install -f -y || true
    # `apt-get install -f` may settle an unsatisfiable dependency by deleting the
    # package dpkg has just unpacked, yet still exit 0. Query the file for its identity, then
    # check with dpkg that precisely that version is installed.
    pkg=$(dpkg-deb -f "$asset_file" Package 2>/dev/null || true)
    pkg_version=$(dpkg-deb -f "$asset_file" Version 2>/dev/null || true)
    state=$(dpkg-query -W -f='${db:Status-Status} ${Version}' "$pkg" 2>/dev/null || true)
    [ -n "$pkg" ] && [ "$state" = "installed $pkg_version" ] || return 1
    remove_stale_appimage
}

install_linux_appimage() {
    pull_asset "${ASSET_PREFIX}-${arch}.AppImage" || return 1
    target_path="/usr/local/bin/$LAUNCHER"
    say "Installing the AppImage to $target_path..."
    chmod +x "$asset_file" || return 1
    if [ -w /usr/local/bin ]; then
        mv "$asset_file" "$target_path" || return 1
    else
        sudo mv "$asset_file" "$target_path" || return 1
        sudo chmod +x "$target_path"
    fi

    apps_dir="$HOME/.local/share/applications"
    icons_dir="$HOME/.local/share/icons"
    mkdir -p "$apps_dir" "$icons_dir"
    fetch "https://raw.githubusercontent.com/$SLUG/$tag/crates/vortyx-desktop/icons/128x128.png" \
        "$icons_dir/$LAUNCHER.png" 2>/dev/null || true
    cat > "$apps_dir/$LAUNCHER.desktop" <<DESKTOP
[Desktop Entry]
Name=$PRODUCT
Comment=SSH dashboard, terminal and SFTP file manager
Exec=$target_path
Icon=$LAUNCHER
Type=Application
Categories=Utility;Network;
Terminal=false
DESKTOP
    say "AppImages need FUSE; if it will not start, install libfuse2 or run it with --appimage-extract-and-run."
}

# Native packages take precedence: they fit into the menu, don't need FUSE and link
# against the distribution's own WebKit. The AppImage serves as the portable fallback.
install_linux() {
    rpm_host=0
    if install_linux_rpm; then ok "$PRODUCT installed."; return 0; else status=$?; fi
    if [ "$status" = 1 ]; then rpm_host=1; warn "the .rpm could not be installed; trying the AppImage"; fi

    # Extracting a .deb on a filesystem managed by RPM is a worse choice than the AppImage.
    if [ "$rpm_host" = 0 ]; then
        if install_linux_deb; then ok "$PRODUCT installed."; return 0; else status=$?; fi
        if [ "$status" = 1 ]; then warn "the .deb could not be installed; trying the AppImage"; fi
    fi

    install_linux_appimage && ok "$PRODUCT installed."
}

install_windows() {
    pull_asset "${ASSET_PREFIX}-${arch}-setup.exe" || return 1
    say "Launching the installer..."
    if have cygpath; then
        cmd //c start "" "$(cygpath -w "$asset_file")" || true
    else
        "$asset_file" || true
    fi
    say "Follow the installer; $PRODUCT will appear in the Start menu."
}

# --- starting point ---------------------------------------------------------

main() {
    case "${1:-}" in
        -h | --help)
            printf 'Usage: install.sh\n\nInstalls the %s desktop app for this machine.\n' "$PRODUCT"
            exit 0
            ;;
    esac

    detect_host
    latest_tag

    workdir=$(mktemp -d)
    trap 'rm -rf "$workdir"' EXIT

    case "$family" in
        macos)   install_macos ;;
        linux)   install_linux ;;
        windows) install_windows ;;
    esac || die "installation failed"

    echo ""
    ok "Done. Launch $PRODUCT from your applications menu."
    say "Project page: https://github.com/$SLUG"
}

main "$@"
