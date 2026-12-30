#!/usr/bin/env bash
set -euo pipefail
umask 022

if [[ $# != 3 ]]; then
    echo "Usage: $0 <release-binary> <version> <output-directory>" >&2
    exit 2
fi

repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
package=send-to-kindle-cosmic
app_id=io.github.gumbarros.SendToKindle
binary=$(realpath -- "$1")
version=$2
output=$(realpath -m -- "$3")
architecture=$(dpkg --print-architecture)

dpkg --validate-version "$version"
[[ -f "$binary" && -x "$binary" ]]
desktop-file-validate "$repo/$app_id.desktop"

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
root="$work/package"
mkdir -p "$root/DEBIAN" "$work/debian" "$output"

cat > "$work/debian/control" <<'CONTROL'
Source: send-to-kindle-cosmic
Section: utils
Priority: optional
Maintainer: Gustavo Barros <52143624+gumbarros@users.noreply.github.com>

Package: send-to-kindle-cosmic
Architecture: any
Description: Send personal documents to Kindle from the COSMIC desktop
CONTROL

install -Dm755 "$binary" "$root/usr/bin/$package"
dependencies=$(cd "$work" && dpkg-shlibdeps -O "package/usr/bin/$package")
dependencies=${dependencies#shlibs:Depends=}
[[ -n "$dependencies" ]]

install -Dm644 "$repo/$app_id.desktop" "$root/usr/share/applications/$app_id.desktop"
install -Dm644 "$repo/assets/$app_id.svg" "$root/usr/share/icons/hicolor/scalable/apps/$app_id.svg"
doc="$root/usr/share/doc/$package"
mkdir -p "$doc"
{
    printf '%s\n\n' 'The delivery protocol adapter is based on stkclient 0.3.0.'
    cat "$repo/LICENSE-stkclient.txt"
    printf '\n%s\n\n' 'The circular frame of the app icon is based on CosmicZap.'
    cat "$repo/LICENSE-cosmiczap.txt"
} > "$doc/copyright"

cat > "$root/DEBIAN/control" <<CONTROL
Package: $package
Version: $version
Architecture: $architecture
Maintainer: Gustavo Barros <52143624+gumbarros@users.noreply.github.com>
Section: utils
Priority: optional
Depends: $dependencies, ca-certificates, libegl1, libsecret-tools, libwayland-client0, libx11-6, xdg-utils
Recommends: gnome-keyring, libvulkan1, xdg-desktop-portal
Homepage: https://github.com/gumbarros/send-to-kindle-cosmic
Description: Send personal documents to Kindle from the COSMIC desktop
 An unofficial desktop app for queuing files, editing document metadata
 and sending personal documents to Kindle devices over Wi-Fi.
CONTROL

dpkg-deb --root-owner-group --build "$root" "$output/${package}_${version}_${architecture}.deb"
