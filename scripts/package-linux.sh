#!/usr/bin/env bash
# Builds Yarumi Photo for Linux and packages it in dist/:
#   yarumi-photo-<v>-linux-x86_64.tar.gz    portable folder with the terminal installer (bin/yarumi-photo-install)
#   yarumi-photo-<v>-x86_64.AppImage        when appimagetool is on PATH (or APPIMAGETOOL names it)
#   yarumi-photo_<v>_amd64.deb              when dpkg-deb is available
#   yarumi-photo-<v>-1.x86_64.rpm           when rpmbuild is available
# The Arch package (packaging/arch/PKGBUILD) and the Flatpak (packaging/flatpak) are built from the
# tar.gz by their own tools; see .github/workflows/package.yml.
#
# xkbcommon is bundled (needs patchelf): without libxkbcommon-x11 the window cannot open on X11, and minimal systems lack
# it. Other libraries (glibc, fontconfig, Wayland/X11, Vulkan) come from the system.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n1)"
id=io.github.Yarumi_Creation.YarumiPhoto
name="yarumi-photo-$version-linux-x86_64"
dist="$root/dist"
out="$dist/$name"
[ "$(uname -m)" = x86_64 ] || { echo "Only x86_64 is packaged" >&2; exit 1; }

export RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-Wl,-rpath,\$ORIGIN/../lib"
cargo build --release --locked --manifest-path "$root/Cargo.toml" -p yarumi-photo -p yarumi-installer \
    --bin yarumi-photo --bin yarumi-photo-install --bin yarumi-photo-uninstall

# --- portable folder -------------------------------------------------------------------------------
rm -rf "$out"
mkdir -p "$out/bin" "$out/lib" "$out/share/applications" "$out/share/metainfo" "$out/share/doc/yarumi-photo"
for b in yarumi-photo yarumi-photo-install yarumi-photo-uninstall; do
    install -m755 "$root/target/release/$b" "$out/bin/$b"
    strip "$out/bin/$b"
done
for l in libxkbcommon.so.0 libxkbcommon-x11.so.0 libxcb-xkb.so.1; do
    src="$(ldconfig -p | awk -v l="$l" '$1 == l && /x86-64/ { print $NF; exit }')"
    [ -n "$src" ] || { echo "$l not found (install libxkbcommon-x11-0)" >&2; exit 1; }
    install -m644 "$src" "$out/lib/$l"
    patchelf --set-rpath '$ORIGIN' "$out/lib/$l"
done
python3 "$root/scripts/licenses.py"
cp "$root"/{LICENSE,README.md,CHANGELOG.md,THIRD_PARTY_NOTICES.md,THIRD_PARTY_LICENSES.html} "$out/share/doc/yarumi-photo/"
cp "$root/packaging/linux/$id.desktop" "$out/share/applications/"
cp "$root/packaging/linux/$id.metainfo.xml" "$out/share/metainfo/"
install -Dm644 "$root/assets/icons/yarumi-photo-256.png" "$out/share/icons/hicolor/256x256/apps/$id.png"
install -Dm644 "$root/assets/icons/yarumi-photo-128.png" "$out/share/icons/hicolor/128x128/apps/$id.png"
cat > "$out/README-LINUX.txt" <<EOF
Yarumi Photo $version for Linux (x86_64)

Run it from here:            ./bin/yarumi-photo
Install it for your user:    ./bin/yarumi-photo-install          (--help for options; no root needed)
Remove that install:         yarumi-photo-install --uninstall   (or ~/.local/opt/yarumi-photo/bin/yarumi-photo-uninstall)

A Vulkan driver (Mesa or your GPU vendor's) makes the canvas faster; without one the processor draws it.
Licences: share/doc/yarumi-photo/THIRD_PARTY_NOTICES.md
EOF

# The bundle must start with its own libraries.
env -u LD_LIBRARY_PATH "$out/bin/yarumi-photo" --version
"$out/bin/yarumi-photo-install" --version

tar -C "$dist" -czf "$out.tar.gz" "$name"
echo "Wrote $out.tar.gz"

# --- system layout shared by the .deb and .rpm: /opt/yarumi-photo plus /usr/bin and /usr/share ------------
sys="$dist/sysroot"
rm -rf "$sys"
mkdir -p "$sys/opt/yarumi-photo" "$sys/usr/bin" "$sys/usr/share"
cp -a "$out/bin" "$out/lib" "$sys/opt/yarumi-photo/"
# The per-user installer belongs to the portable folder, not to a system package.
rm "$sys/opt/yarumi-photo/bin/yarumi-photo-install" "$sys/opt/yarumi-photo/bin/yarumi-photo-uninstall"
ln -s /opt/yarumi-photo/bin/yarumi-photo "$sys/usr/bin/yarumi-photo"
cp -a "$out/share/." "$sys/usr/share/"

# --- .deb ------------------------------------------------------------------------------------------
if command -v dpkg-deb >/dev/null; then
    deb="$dist/debroot"
    rm -rf "$deb"
    cp -a "$sys" "$deb"
    mkdir -p "$deb/DEBIAN"
    cat > "$deb/DEBIAN/control" <<EOF
Package: yarumi-photo
Version: $version
Architecture: amd64
Maintainer: Yarumi Creation <noreply@github.com>
Installed-Size: $(du -sk "$sys" | cut -f1)
Depends: libc6 (>= 2.35), libgcc-s1, libfontconfig1, libfreetype6, libx11-6, libx11-xcb1, libxcursor1, libxi6, libwayland-client0
Recommends: libvulkan1, mesa-vulkan-drivers, xdg-desktop-portal
Section: graphics
Priority: optional
Homepage: https://github.com/Yarumi-Creation/yarumi-photo-editor-desktop-rust
Description: native photo editor and photo library
 Layers, masks and adjustments in 8, 16 and 32 bits, RAW developing, a photo
 library, HDR, panorama and focus merging, and batch conversion.
EOF
    dpkg-deb --root-owner-group --build "$deb" "$dist/yarumi-photo_${version}_amd64.deb"
    rm -rf "$deb"
fi

# --- .rpm ------------------------------------------------------------------------------------------
if command -v rpmbuild >/dev/null; then
    top="$dist/rpmbuild"
    rm -rf "$top"
    mkdir -p "$top/SPECS"
    sed -e "s|@VERSION@|$version|" -e "s|@ROOT@|$sys|" "$root/packaging/rpm/yarumi-photo.spec" > "$top/SPECS/yarumi-photo.spec"
    rpmbuild -bb --define "_topdir $top" "$top/SPECS/yarumi-photo.spec"
    cp "$top"/RPMS/x86_64/*.rpm "$dist/"
    rm -rf "$top"
fi

# --- AppImage --------------------------------------------------------------------------------------
tool="${APPIMAGETOOL:-$(command -v appimagetool || true)}"
if [ -n "$tool" ]; then
    app="$dist/YarumiPhoto.AppDir"
    rm -rf "$app"
    mkdir -p "$app/usr"
    cp -a "$out/bin" "$out/lib" "$out/share" "$app/usr/"
    rm "$app/usr/bin/yarumi-photo-install" "$app/usr/bin/yarumi-photo-uninstall"
    cp "$out/share/applications/$id.desktop" "$app/"
    cp "$root/assets/icons/yarumi-photo.png" "$app/$id.png"
    cat > "$app/AppRun" <<'EOF'
#!/bin/sh
here="$(dirname "$(readlink -f "$0")")"
exec "$here/usr/bin/yarumi-photo" "$@"
EOF
    chmod +x "$app/AppRun"
    ARCH=x86_64 "$tool" --no-appstream "$app" "$dist/yarumi-photo-$version-x86_64.AppImage"
    rm -rf "$app"
fi

rm -rf "$sys" "$out"
ls -l "$dist"
