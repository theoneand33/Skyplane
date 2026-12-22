#!/usr/bin/env bash
# Checks who gets the keys: Cloudglide's text field while it is open, and the user's window again afterwards.
# It types on the real desktop, into a new file in TextEdit, so the terminal needs the Accessibility permission.
#
#   scripts/check-keys.sh dist/Cloudglide.app [folder for pictures]
set -euo pipefail
program="${1:?Expected the path of Cloudglide.app}/Contents/MacOS/Cloudglide"
pictures="${2:-}"
home="$(mktemp -d "${TMPDIR:-/tmp}/cloudglide-keys.XXXXXX")"
running=""
finish() {
  [[ -z "$running" ]] || kill "$running" 2>/dev/null || true
  rm -rf "$home"
}
trap finish EXIT

type_keys() { osascript -e "tell application \"System Events\" to $1"; sleep 1; }
picture() { [[ -z "$pictures" ]] || screencapture -x "$pictures/$1.png"; }
written() { osascript -e 'tell application "TextEdit" to get text of front document'; }

echo "start " > "$home/keys.txt"
open -a TextEdit "$home/keys.txt"
data="$home/Library/Application Support/Cloudglide"
mkdir -p "$data"
echo '{"is_set_up": true}' > "$data/settings.json"
HOME="$home" "$program" &
running=$!
sleep 8
osascript -e 'tell application "TextEdit" to activate'
sleep 1
picture resting

type_keys 'key code 38 using {command down, shift down}'
type_keys 'keystroke "draft"'
picture composer
if [[ "$(written)" == *draft* ]]; then
  echo "The text field did not get the keys." >&2
  exit 1
fi
type_keys 'key code 53'
type_keys 'keystroke "after"'
picture closed
if [[ "$(written)" != *after* ]]; then
  echo "The user's window did not get the keys back. It has: $(written)" >&2
  exit 1
fi
osascript -e 'tell application "TextEdit" to close front document saving no'
kill "$running"
wait "$running"
running=""
echo "The keys go where they should."
