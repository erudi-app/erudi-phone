#!/bin/bash
# Tries install.sh in a throwaway home, without an owner: no service is started, nothing on this Mac changes.
# Usage: scripts/install.test.sh <folder with a signed erudi-phone-macos.zip and its .sha256>
set -u
here="$(cd "$(dirname "$0")" && pwd)"; signed="$(cd "$1" && pwd)"; failed=0
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
try() { # wanted text, release folder, then the way to run it
  local wanted="$1" out; export ERUDI_PHONE_RELEASE="file://$2"; out=$(HOME="$tmp/home" "${@:3}" 2>&1)
  case "$out" in *"$wanted"*) echo "ok    $wanted";; *) echo "FAIL  wanted: $wanted / got: $out"; failed=1;; esac
}
program="$tmp/home/.local/opt/erudi-phone/erudi-phone"; mkdir -p "$tmp/home"
piped() { bash -s < "$here/install.sh"; }

mkdir "$tmp/damaged" "$tmp/stranger" "$tmp/empty"
cp "$signed"/erudi-phone-macos.zip* "$tmp/damaged"; echo x >> "$tmp/damaged/erudi-phone-macos.zip"
unzip -qo "$signed/erudi-phone-macos.zip" -d "$tmp/stranger"
(cd "$tmp/stranger" && codesign --force -s - erudi-phone 2>/dev/null && zip -q erudi-phone-macos.zip erudi-phone LICENSE THIRD-PARTY-LICENCES.txt && shasum -a 256 erudi-phone-macos.zip > erudi-phone-macos.zip.sha256)

try "The download failed" "$tmp/empty" "$here/install.sh"
try "The download is damaged" "$tmp/damaged" "$here/install.sh"
try "not signed by Erudi" "$tmp/stranger" "$here/install.sh"
[ ! -e "$program" ] && echo "ok    nothing installed so far" || { echo "FAIL  something was installed"; failed=1; }
try "Now run: erudi-phone install --owner" "$signed" piped
"$program" --version && [ -L "$tmp/home/.local/bin/erudi-phone" ] || { echo "FAIL  not installed"; failed=1; }
codesign --force -s - "$program" 2>/dev/null
try "macOS forgets its permissions" "$signed" "$here/install.sh"
try "Unknown option" "$signed" "$here/install.sh" --what
exit $failed
