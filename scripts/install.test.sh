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
older() { printf '#!/bin/sh\necho erudi-phone 0.0.1\n' > "$program"; chmod +x "$program"; }
older
export ERUDI_PHONE_VERSION=9.9.9; try "does not run on this Mac" "$signed" "$here/install.sh" --files-only; unset ERUDI_PHONE_VERSION
[ "$("$program" --version)" = "erudi-phone 0.0.1" ] && echo "ok    another version than expected changes nothing" || { echo "FAIL  replaced by an unexpected version"; failed=1; }
for time in first second; do
  HOME="$tmp/home" ERUDI_PHONE_RELEASE="file://$signed" "$here/install.sh" --files-only >/dev/null 2>&1 || { echo "FAIL  $time time"; failed=1; }
  [ "$("$program.previous" --version)" = "erudi-phone 0.0.1" ] && [ "$("$program" --version)" != "erudi-phone 0.0.1" ] \
    && echo "ok    replaced, and the version before is kept ($time time)" || { echo "FAIL  nothing to go back to ($time time)"; failed=1; }
done
try "Unknown option" "$signed" "$here/install.sh" --what
exit $failed
