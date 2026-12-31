#!/bin/bash
# Signs a binary with a local certificate, so that macOS keeps its permissions from one build to the next.
# Usage: scripts/sign.sh <binary>
set -euo pipefail
dir="$HOME/.config/erudi-phone-signing"; keychain="$dir/signing.keychain-db"
name="Erudi Phone local signing"

if [ ! -f "$keychain" ]; then
  mkdir -p -m 700 "$dir"
  tmp=$(mktemp -d); trap 'rm -rf "$tmp" "$keychain"' EXIT   # an unfinished keychain is thrown away
  (umask 077; /usr/bin/openssl rand -hex 24 > "$dir/password")
  password=$(cat "$dir/password")
  printf '%s\n' '[req]' 'distinguished_name=dn' 'x509_extensions=ext' 'prompt=no' '[dn]' "CN=$name" '[ext]' \
    'basicConstraints=critical,CA:false' 'keyUsage=critical,digitalSignature' 'extendedKeyUsage=critical,codeSigning' > "$tmp/config"
  /usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -days 7300 -config "$tmp/config" -keyout "$tmp/key" -out "$tmp/cert" 2>/dev/null
  /usr/bin/openssl pkcs12 -export -inkey "$tmp/key" -in "$tmp/cert" -out "$tmp/identity.p12" -passout "file:$dir/password"
  security create-keychain -p "$password" "$keychain"
  security set-keychain-settings "$keychain"
  security import "$tmp/identity.p12" -f pkcs12 -k "$keychain" -P "$password" -T /usr/bin/codesign >/dev/null
  security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain" >/dev/null
  rm -rf "$tmp"; trap - EXIT
fi

security unlock-keychain -p "$(cat "$dir/password")" "$keychain"
identity=$(security find-identity -p codesigning "$keychain" | awk '/Erudi Phone/ {print $2; exit}')

# codesign only looks in the search list: add ours for the time of one signature.
before=(); while IFS= read -r line; do before+=("$line"); done < <(security list-keychains -d user | sed -E 's/^ *"(.*)"$/\1/')
trap 'security list-keychains -d user -s "${before[@]}"' EXIT
security list-keychains -d user -s "${before[@]}" "$keychain"
codesign --force -s "$identity" -i app.erudi.phone "$1"
codesign --verify --strict "$1"
