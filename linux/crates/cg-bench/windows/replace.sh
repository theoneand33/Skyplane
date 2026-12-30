#!/bin/bash
# Replaces the text of fields in real windows in several ways, each on an Xvfb display of its own:
#   replace.sh BENCH RUNS [WINDOW...]
# BENCH is the built skyplane-desktop-bench. FIELDS=MovesLate,Moves tries only these fields, and WAYS=pause,poll,set these ways.
# OLD is the text that is in the fields of GTK and Qt first. Windows: chromium electron gtk3 gtk4 qt-widgets qt-quick. Needs Xvfb, openbox,
# xdotool, at-spi2-core and PyGObject, the libraries of Qt 6, and the program of Electron in ELECTRON.
set -u
# Electron dies with its session, and its dump would take many gigabytes.
ulimit -c 0
here=$(dirname "$(realpath "$0")")

if [ "${1:-}" != --inside ]; then
  bench=$(realpath "$1") runs=$2; shift 2
  [ $# -gt 0 ] || set -- chromium electron gtk3 gtk4 qt-widgets qt-quick
  work=$(mktemp -d); number=${DISPLAY_FROM:-90}
  for window in "$@"; do
    number=$((number + 1)); mkdir -p "$work/$window"/{home,run}; chmod 700 "$work/$window/run"
    DISPLAY=:$number timeout 600 dbus-run-session -- "$0" --inside "$window" "$work/$window" "$bench" "$runs" \
      >"$work/$window/result" 2>"$work/$window/errors" &
  done
  wait
  for window in "$@"; do echo "== $window"; cat "$work/$window/result"; tail -1 "$work/$window/errors"; done
  echo "logs: $work"
  exit
fi

window=$2 work=$3 bench=$4 runs=$5
export HOME=$work/home XDG_RUNTIME_DIR=$work/run GDK_BACKEND=x11
unset WAYLAND_DISPLAY AT_SPI_BUS_ADDRESS
trap 'kill $(jobs -p) 2>/dev/null' EXIT
until_true() { for _ in {1..100}; do "$@" >/dev/null 2>&1 && return; sleep .1; done; echo "never true: $*"; exit 1; }
a11y() { gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus --method "$@"; }
Xvfb "$DISPLAY" -screen 0 1280x800x24 -nolisten tcp -noreset >&2 & until_true xdotool getdisplaygeometry
openbox >&2 & until_true sh -c 'xprop -root _NET_SUPPORTED | grep -q ACTIVE_WINDOW'
/usr/libexec/at-spi-bus-launcher --launch-immediately >&2 & until_true a11y org.a11y.Bus.GetAddress
bus=$(a11y org.a11y.Bus.GetAddress | grep -o "unix:[^']*")
# Nothing starts it by itself without systemd.
AT_SPI_BUS_ADDRESS=$bus DBUS_SESSION_BUS_ADDRESS=$bus /usr/libexec/at-spi2-registryd >&2 &
until_true gdbus call --address "$bus" --dest org.a11y.atspi.Registry --object-path /org/a11y/atspi/accessible/root --method org.a11y.atspi.Accessible.GetChildren
a11y org.freedesktop.DBus.Properties.Set org.a11y.Status IsEnabled '<true>' >/dev/null

case $window in
  chromium) chromium --no-sandbox --no-first-run --disable-gpu --window-size=900,700 --app="file://$here/replace.html" & ;;
  electron) "$ELECTRON" --no-sandbox --disable-gpu "$here/replace_electron" & ;;
  gtk3) python3 "$here/replace_gtk.py" 3.0 & ;;
  gtk4) python3 "$here/replace_gtk.py" 4.0 & ;;
  qt-*) QT_QPA_PLATFORM=xcb python3 "$here/replace_qt.py" "${window#qt-}" & ;;
esac >&2
until_true xdotool search --onlyvisible --name '^Replace'
xdotool windowactivate --sync "$(xdotool search --onlyvisible --name '^Replace' | tail -1)"; sleep 1.5
"$bench" replace --runs "$runs" ${FIELDS:+--field "$FIELDS"} ${WAYS:+--way "$WAYS"}
