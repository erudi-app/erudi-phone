#!/bin/bash
# Builds heyboss and puts it in place. Run it again to update.
# Usage: scripts/install.sh [phone number or Apple Account address of the owner]
set -euo pipefail
cd "$(dirname "$0")/.."
[ "$(uname)" = Darwin ] || { echo "heyboss needs macOS."; exit 1; }
[ "$(sw_vers -productVersion | cut -d. -f1)" -ge 14 ] || { echo "heyboss needs macOS 14 or newer."; exit 1; }
command -v cargo >/dev/null || { echo "Rust is missing: see https://rustup.rs, then run this again."; exit 1; }

cargo build --release
place="$HOME/.local/opt/heyboss"
mkdir -p "$place" "$HOME/.local/bin"
cp target/release/heyboss "$place/heyboss.new"
scripts/sign.sh "$place/heyboss.new"          # macOS keeps the permissions from one version to the next
mv "$place/heyboss.new" "$place/heyboss"
ln -sf "$place/heyboss" "$HOME/.local/bin/heyboss"

if [ $# -gt 0 ]; then
  "$place/heyboss" install --owner "$1"
elif [ -f "$HOME/.config/heyboss/config.json" ]; then
  "$place/heyboss" install
else
  echo "Now run: heyboss install --owner <your phone number, with its country code>"
fi
if ! command -v heyboss >/dev/null; then
  echo; echo "Add heyboss to your PATH, then open a new terminal and restart Claude Code:"
  echo "  echo 'export PATH=\"\$HOME/.local/bin:\$PATH\"' >> ~/.zshrc"
fi
cat <<TXT

Next, in System Settings > Privacy & Security (click +, then Shift-Command-G to paste the path):
  Full Disk Access    $place/heyboss
  Accessibility       the same, for phone calls only
macOS asks for the rest itself: Messages at the first message, Microphone at the first call. Be at the Mac for both.
If it does not start: tail ~/.local/state/heyboss/service.log
TXT
