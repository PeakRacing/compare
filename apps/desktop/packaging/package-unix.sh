#!/usr/bin/env bash
# Package the native binary on its own operating system.
set -euo pipefail
exe="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
version=$("$exe" --version)
[[ "$version" =~ ^Compare\ ([0-9]+\.[0-9]+\.[0-9]+)$ ]]
version=${BASH_REMATCH[1]}
mkdir -p "$2"
dist=$(cd "$2" && pwd)
repo=$(cd "$(dirname "$0")/../../.." && pwd)
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
cd "$stage"

case "$(uname -s)" in
Linux)
    arch=$(dpkg --print-architecture)
    tar -czf "$dist/Compare-$version-linux-$arch.tar.gz" -C "$(dirname "$exe")" Compare
    mkdir unpack
    tar -xzf "$dist/Compare-$version-linux-$arch.tar.gz" -C unpack
    python3 "$repo/scripts/check-native-launcher.py" unpack/Compare
    install -Dm755 "$exe" pkg/usr/bin/Compare
    install -Dm644 "$repo/assets/icon-source.png" pkg/usr/share/icons/hicolor/1024x1024/apps/compare-workbench.png
    mkdir -p pkg/usr/share/applications pkg/DEBIAN debian
    cat > pkg/usr/share/applications/compare-workbench.desktop <<EOF
[Desktop Entry]
Type=Application
Name=Compare
Exec=Compare %F
Icon=compare-workbench
Categories=Development;Utility;
Terminal=false
EOF
    printf 'Source: compare-workbench\nSection: utils\nPriority: optional\nMaintainer: PeakRacing <noreply@users.noreply.github.com>\n\nPackage: compare-workbench\nArchitecture: any\nDescription: Native file comparison tool\n' > debian/control
    depends=$(dpkg-shlibdeps -O -e"$exe")
    cat > pkg/DEBIAN/control <<EOF
Package: compare-workbench
Version: $version
Architecture: $arch
Maintainer: PeakRacing <noreply@users.noreply.github.com>
Depends: ${depends#shlibs:Depends=}
Description: Native file comparison and merge tool
EOF
    deb="$dist/Compare-$version-linux-$arch.deb"
    dpkg-deb --root-owner-group --build pkg "$deb"
    sudo apt-get install -y "$deb"
    python3 "$repo/scripts/check-native-launcher.py" /usr/bin/Compare
    sudo dpkg --remove compare-workbench
    ;;
Darwin)
    arch=$(uname -m)
    app=Compare.app/Contents
    mkdir -p "$app/MacOS" "$app/Resources" Compare.iconset
    install -m755 "$exe" "$app/MacOS/Compare"
    for size in 16 32 128 256 512; do
        sips -z "$size" "$size" "$repo/assets/icon-source.png" --out "Compare.iconset/icon_${size}x${size}.png" >/dev/null
        double=$((2 * size))
        sips -z "$double" "$double" "$repo/assets/icon-source.png" --out "Compare.iconset/icon_${size}x${size}@2x.png" >/dev/null
    done
    iconutil -c icns Compare.iconset -o "$app/Resources/Compare.icns"
    cat > "$app/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>dev.codecomparison.native.preview</string>
<key>CFBundleName</key><string>Compare</string>
<key>CFBundleExecutable</key><string>Compare</string>
<key>CFBundleIconFile</key><string>Compare.icns</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>$version</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
EOF
    plutil -lint "$app/Info.plist"
    codesign --force --sign - Compare.app
    zipfile="$dist/Compare-$version-macos-$arch.zip"
    ditto -c -k --keepParent Compare.app "$zipfile"
    ditto -x -k "$zipfile" unpack
    codesign --verify --strict unpack/Compare.app
    python3 "$repo/scripts/check-native-launcher.py" unpack/Compare.app/Contents/MacOS/Compare
    pkg="$dist/Compare-$version-macos-$arch.pkg"
    mkdir -p pkgroot/Applications
    ditto Compare.app pkgroot/Applications/Compare.app
    pkgbuild --analyze --root pkgroot components.plist
    /usr/libexec/PlistBuddy -c 'Set :0:BundleIsRelocatable false' components.plist
    pkgbuild --root pkgroot --component-plist components.plist --install-location / --identifier dev.codecomparison.native.preview --version "$version" "$pkg"
    sudo installer -pkg "$pkg" -target /
    python3 "$repo/scripts/check-native-launcher.py" /Applications/Compare.app/Contents/MacOS/Compare
    ;;
*) echo 'Linux or macOS required' >&2; exit 1 ;;
esac
