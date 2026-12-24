# RPM of the prebuilt Linux bundle (scripts/package-linux.sh fills the @...@ values and builds it).
# Libraries Yarumi Photo bundles in /opt/yarumi-photo/lib are neither provided to nor required from the system.
%global __provides_exclude_from ^/opt/yarumi-photo/.*$
%global __requires_exclude ^lib(xkbcommon|xkbcommon-x11|xcb-xkb).so.*$
%global debug_package %{nil}
# The bundle is already stripped and uses $ORIGIN rpaths; leave the files as built.
%global __os_install_post %{nil}

Name:           yarumi-photo
Version:        @VERSION@
Release:        1
Summary:        Native photo editor and photo library
# Yarumi Photo's own licence is not chosen yet (see THIRD_PARTY_NOTICES.md).
License:        NOASSERTION
URL:            https://github.com/Yarumi-Creation/yarumi-photo-editor-desktop-rust
ExclusiveArch:  x86_64
# Loaded at run time, so rpm does not see them.
Requires:       libX11, libX11-xcb, libXcursor, libXi, libwayland-client
Recommends:     vulkan-loader
Recommends:     mesa-vulkan-drivers
Recommends:     xdg-desktop-portal

%description
Yarumi Photo is a native photo editor: layers, masks and adjustments in 8, 16 and 32 bits, RAW developing, a photo
library, HDR, panorama and focus merging, and batch conversion.

%install
cp -a @ROOT@/. %{buildroot}/

%files
/opt/yarumi-photo
/usr/bin/yarumi-photo
/usr/share/applications/io.github.Yarumi_Creation.YarumiPhoto.desktop
/usr/share/icons/hicolor/256x256/apps/io.github.Yarumi_Creation.YarumiPhoto.png
/usr/share/icons/hicolor/128x128/apps/io.github.Yarumi_Creation.YarumiPhoto.png
/usr/share/metainfo/io.github.Yarumi_Creation.YarumiPhoto.metainfo.xml
/usr/share/doc/yarumi-photo
