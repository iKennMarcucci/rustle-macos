#!/bin/bash
set -euo pipefail

repo="iKennMarcucci/rustle-macos"
app="Rustle.app"
version="${RUSTLE_VERSION:-}"
download="${RUSTLE_DOWNLOAD_URL:-}"
target="${RUSTLE_INSTALL_DIR:-}"
work=""
mount=""
mounted=0

fail() {
  printf 'rustle-install: %s\n' "$1" >&2
  exit 1
}

cleanup() {
  if [ "$mounted" = 1 ]; then
    hdiutil detach -quiet "$mount" || hdiutil detach -quiet -force "$mount" || true
  fi
  if [ -n "$work" ]; then
    rm -rf "$work"
  fi
}
trap cleanup EXIT

[ "$(uname -s)" = "Darwin" ] || fail "Rustle runs only on macOS."
[ "$(sysctl -in hw.optional.arm64)" = "1" ] || fail "Rustle needs a Mac with Apple silicon."
major="$(sw_vers -productVersion | cut -d. -f1)"
[ "$major" -ge 14 ] || fail "Rustle needs macOS 14 Sonoma or later."

if [ -z "$version" ]; then
  version="$(curl -fsL "https://api.github.com/repos/$repo/releases/latest" 2>/dev/null | plutil -extract tag_name raw -o - - 2>/dev/null)" ||
    fail "Could not find the latest release. To install a pre-release, set RUSTLE_VERSION (for example v0.1.0-rc.1)."
fi
case "$version" in v*) ;; *) version="v$version" ;; esac
[[ "$version" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] || fail "Unknown version: $version"

if [ -z "$target" ]; then
  target="/Applications"
  [ -w "$target" ] || target="$HOME/Applications"
fi
mkdir -p "$target" || fail "Could not create $target."
[ -w "$target" ] || fail "Cannot write to $target."

dmg="Rustle-${version#v}-arm64.dmg"
base="${download:-https://github.com/$repo/releases/download/$version}"
work="$(mktemp -d)"
mount="$work/mount"

printf 'Downloading Rustle %s\n' "$version"
curl -fL --progress-bar -o "$work/$dmg" "$base/$dmg" || fail "Could not download $dmg."
curl -fsSL -o "$work/$dmg.sha256" "$base/$dmg.sha256" || fail "Could not download the checksum of $dmg."
(cd "$work" && shasum -a 256 -c "$dmg.sha256" >/dev/null 2>&1) || fail "The download is damaged: its checksum does not match."

mkdir "$mount"
hdiutil attach -quiet -nobrowse -readonly -noautoopen -mountpoint "$mount" "$work/$dmg" ||
  fail "Could not open the disk image."
mounted=1
[ -d "$mount/$app" ] || fail "The disk image has no $app."
codesign --verify --deep --strict "$mount/$app" 2>/dev/null || fail "The app's signature is not valid."

dest="$target/$app"
staged="$target/.Rustle-installing.app"
rm -rf "$staged"
ditto "$mount/$app" "$staged" || fail "Could not copy Rustle to $target."
rm -rf "$dest"
mv "$staged" "$dest" || fail "Could not move Rustle into $target."

printf 'Rustle %s is installed in %s\n' "$version" "$dest"
if pgrep -f "$dest/Contents/MacOS/rustle" >/dev/null 2>&1; then
  printf 'Quit and reopen Rustle to start the new version.\n'
else
  printf 'Open it with: open "%s"\n' "$dest"
fi
