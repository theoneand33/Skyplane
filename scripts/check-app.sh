#!/usr/bin/env bash
# Checks a built application: its signature, that it starts without the build's files, and that it ends when
# asked. It shows the bar for a few seconds.
#
#   scripts/check-app.sh dist/Cloudglide.app [picture of the screen.png]
set -euo pipefail
app="${1:?Expected the path of Cloudglide.app}"
picture="${2:-}"
program="$app/Contents/MacOS/Cloudglide"

codesign --verify --deep --strict "$app"
lipo "$program" -verify_arch arm64
test -s "$app/Contents/Resources/Cloudglide.icns"
test -s "$app/Contents/Resources/LICENSE"
if otool -l "$program" | grep -A2 LC_RPATH | grep "path /"; then
  echo "The program looks for its libraries outside of the application." >&2
  exit 1
fi

# A home of its own, so that the user's settings stay as they are.
home="$(mktemp -d "${TMPDIR:-/tmp}/cloudglide-check.XXXXXX")"
trap 'rm -rf "$home"' EXIT
export HOME="$home"
version="$("$program" --version)"
echo "$version"
"$program" providers

"$program" &
running=$!
sleep 8
if ! kill -0 "$running" 2>/dev/null; then
  echo "Cloudglide ended by itself." >&2
  exit 1
fi
if [[ -n "$picture" ]]; then
  screencapture -x "$picture"
fi
kill "$running"
wait "$running"
test -s "$home/Library/Application Support/Cloudglide/memory.sqlite3"
echo "The application starts, shows its bar and ends."
