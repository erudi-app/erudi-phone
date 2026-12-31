#!/bin/bash
# Puts Erudi Phone in place. Run it again to update.
#   curl -fsSL https://raw.githubusercontent.com/erudi-app/erudi-phone/main/scripts/install.sh | bash -s -- "+15551234567"
#   scripts/install.sh --build [owner]     builds it from this copy of the code instead (needs Rust)
#   --files-only                           replaces the files, and leaves the service alone (used by automatic updates)
# The owner is the number or address that their iPhone sends iMessages from. Not needed to update.
set -euo pipefail

main() {
  local build="" files="" owner="" place="$HOME/.local/opt/erudi-phone" new changed="" skill="connectors/claude-code/skills/erudi-phone"
  local ours='identifier "app.erudi.phone" and anchor apple generic and certificate leaf[subject.OU] = "FAF8JCAT86"'
  local from="${ERUDI_PHONE_RELEASE:-https://github.com/erudi-app/erudi-phone/releases/latest/download}"
  for word in "$@"; do
    case "$word" in --build) build=yes;; --files-only) files=yes;; -*) stop "Unknown option: $word";; *) owner="$word";; esac
  done
  [ "$(uname)" = Darwin ] || stop "Erudi Phone needs macOS."
  [ "$(sw_vers -productVersion | cut -d. -f1)" -ge 14 ] || stop "Erudi Phone needs macOS 14 or newer."
  mkdir -p "$place" "$HOME/.local/bin"
  new="$place/erudi-phone.new"

  if [ -n "$build" ]; then
    cd "$(dirname "${BASH_SOURCE[0]:-/nowhere/x}")/.." 2>/dev/null && [ -f Cargo.toml ] || stop "--build works from a copy of the repository."
    command -v cargo >/dev/null || stop "Rust is missing: see https://rustup.rs, then run this again."
    cargo build --release
    cp target/release/erudi-phone "$new"
    scripts/sign.sh "$new"          # macOS keeps the permissions from one build to the next
  else
    folder=$(mktemp -d); trap 'rm -rf "$folder"' EXIT
    echo "Downloading Erudi Phone..."
    curl -fsSL "$from/erudi-phone-macos.zip" -o "$folder/erudi-phone-macos.zip" || stop "The download failed. Nothing was changed."
    curl -fsSL "$from/erudi-phone-macos.zip.sha256" -o "$folder/sum" || stop "The download failed. Nothing was changed."
    (cd "$folder" && shasum -a 256 -c sum >/dev/null 2>&1) || stop "The download is damaged. Nothing was changed."
    unzip -qo "$folder/erudi-phone-macos.zip" -d "$folder"
    codesign --verify --strict -R="$ours" "$folder/erudi-phone" 2>/dev/null || stop "This program was not signed by Erudi. Nothing was changed."
    cp "$folder/erudi-phone" "$new"
    # Before anything changes: does it run on this Mac, and is it the version we expect?
    case "$("$new" --version 2>/dev/null)" in
      "erudi-phone "${ERUDI_PHONE_VERSION:-[0-9]}*) ;;
      *) rm -f "$new"; stop "The new program does not run on this Mac. Nothing was changed.";;
    esac
    skill="$folder/skill"
    cp "$folder/LICENSE" "$folder/THIRD-PARTY-LICENCES.txt" "$place/"
  fi

  # macOS ties its permissions to who signed the program.
  if [ -f "$place/erudi-phone" ] && [ "$(signer "$place/erudi-phone")" != "$(signer "$new")" ]; then changed=yes; fi
  [ ! -f "$place/erudi-phone" ] || cp -p "$place/erudi-phone" "$place/erudi-phone.previous"
  mv "$new" "$place/erudi-phone"
  ln -sf "$place/erudi-phone" "$HOME/.local/bin/erudi-phone"

  agents
  [ -z "$files" ] || return 0

  if [ -n "$owner" ]; then
    "$place/erudi-phone" install --owner "$owner"
  elif [ -f "$HOME/.config/erudi-phone/config.json" ]; then
    "$place/erudi-phone" install
  else
    echo "Now run: erudi-phone install --owner <the number or address your iPhone sends iMessages from>"
  fi
  if ! command -v erudi-phone >/dev/null; then
    printf '\n%s\n%s\n' "Add Erudi Phone to your PATH, then open a new terminal:" \
      "  echo 'export PATH=\"\$HOME/.local/bin:\$PATH\"' >> ~/.zshrc"
  fi
  if [ -n "$changed" ]; then
    printf '\n%s\n' "The program is now signed by somebody else than before, so macOS forgets its permissions. In each list below, select the old erudi-phone line, remove it with -, then add it again."
  fi
  cat <<TXT

Next, in System Settings > Privacy & Security (click +, then Shift-Command-G to paste the path):
  Full Disk Access    $place/erudi-phone
  Accessibility       the same, for phone calls only
macOS asks for the rest itself: Messages at the first message, Microphone at the first call. Be at the Mac for both.
Then: erudi-phone check
If it does not start: tail ~/.local/state/erudi-phone/service.log
TXT
}

# What the agents have installed follows the program. Only what is already there, and never at the cost of the update.
agents() {
  local claude codex="$HOME/.codex/skills/erudi-phone"
  if grep -qs '"erudi-phone@erudi"' "$HOME/.claude/plugins/installed_plugins.json"; then
    for claude in "$HOME/.local/bin/claude" /opt/homebrew/bin/claude /usr/local/bin/claude "$(command -v claude || true)"; do
      [ -x "$claude" ] || continue
      { "$claude" plugin marketplace update erudi && "$claude" plugin update erudi-phone@erudi; } </dev/null >/dev/null 2>&1 \
        && echo "The Claude Code plugin is up to date. Open sessions take it with /reload-plugins." || echo "The Claude Code plugin could not be updated: run claude plugin update erudi-phone@erudi" >&2
      break
    done
  fi
  if [ -d "$codex" ] && [ -d "$skill" ]; then
    cp -R "$skill/." "$codex/" && echo "The Codex skill is up to date."
  fi
}

stop() { echo "$1" >&2; exit 1; }
signer() { codesign -dvv "$1" 2>&1 | grep '^Authority=' | head -1; }

main "$@"   # last, so that an interrupted download of this script runs nothing
