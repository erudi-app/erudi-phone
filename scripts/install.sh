#!/bin/bash
# Builds Erudi Phone and puts it in place. Run it again to update.
# Usage: scripts/install.sh [phone number or Apple Account address of the owner]
set -euo pipefail
cd "$(dirname "$0")/.."
[ "$(uname)" = Darwin ] || { echo "Erudi Phone needs macOS."; exit 1; }
[ "$(sw_vers -productVersion | cut -d. -f1)" -ge 14 ] || { echo "Erudi Phone needs macOS 14 or newer."; exit 1; }
command -v cargo >/dev/null || { echo "Rust is missing: see https://rustup.rs, then run this again."; exit 1; }

cargo build --release
place="$HOME/.local/opt/erudi-phone"
mkdir -p "$place" "$HOME/.local/bin"
cp target/release/erudi-phone "$place/erudi-phone.new"
scripts/sign.sh "$place/erudi-phone.new"          # macOS keeps the permissions from one version to the next
mv "$place/erudi-phone.new" "$place/erudi-phone"
ln -sf "$place/erudi-phone" "$HOME/.local/bin/erudi-phone"

if [ $# -gt 0 ]; then
  "$place/erudi-phone" install --owner "$1"
elif [ -f "$HOME/.config/erudi-phone/config.json" ]; then
  "$place/erudi-phone" install
else
  echo "Now run: erudi-phone install --owner <your phone number, with its country code>"
fi
if ! command -v erudi-phone >/dev/null; then
  echo; echo "Add Erudi Phone to your PATH, then open a new terminal and restart Claude Code:"
  echo "  echo 'export PATH=\"\$HOME/.local/bin:\$PATH\"' >> ~/.zshrc"
fi
cat <<TXT

Next, in System Settings > Privacy & Security (click +, then Shift-Command-G to paste the path):
  Full Disk Access    $place/erudi-phone
  Accessibility       the same, for phone calls only
macOS asks for the rest itself: Messages at the first message, Microphone at the first call. Be at the Mac for both.
If it does not start: tail ~/.local/state/erudi-phone/service.log
TXT
