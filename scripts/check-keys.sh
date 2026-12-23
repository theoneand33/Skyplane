#!/usr/bin/env bash
# Checks who gets the keys: Skyplane's text field while it is open, and the user's window again afterwards.
# It types on the real desktop, into a new file in TextEdit, so the terminal needs the Accessibility permission.
#
#   scripts/check-keys.sh dist/Skyplane.app [folder for pictures]
set -euo pipefail
program="${1:?Expected the path of Skyplane.app}/Contents/MacOS/Skyplane"
pictures="${2:-}"
home="$(mktemp -d "${TMPDIR:-/tmp}/skyplane-desktop-keys.XXXXXX")"
running=""
finish() {
  [[ -z "$running" ]] || kill "$running" 2>/dev/null || true
  rm -rf "$home"
}
trap finish EXIT

type_keys() { osascript -e "tell application \"System Events\" to $1"; sleep 1; }
picture() { [[ -z "$pictures" ]] || screencapture -x "$pictures/$1.png"; }
# Not from TextEdit itself: macOS first asks the user whether the terminal may control it, and waits for the answer.
written() {
  osascript -e 'tell application "System Events" to get value of text area 1 of scroll area 1 of window 1 of process "TextEdit"'
}

echo "start " > "$home/keys.txt"
open -a TextEdit "$home/keys.txt"
data="$home/Library/Application Support/Skyplane"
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
text="$(written)"
if [[ "$text" == *draft* ]]; then
  echo "The text field did not get the keys." >&2
  exit 1
fi
type_keys 'key code 53'
type_keys 'keystroke "after"'
picture closed
text="$(written)"
if [[ "$text" != *after* ]]; then
  echo "The user's window did not get the keys back. It has: $text" >&2
  exit 1
fi
type_keys 'keystroke "w" using command down'
kill "$running"
wait "$running"
running=""
echo "The keys go where they should."
