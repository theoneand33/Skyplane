# argv: version. What each field does with Ctrl+A is told in ../src/stages/replace.rs. F9 tells what is in them,
# and under "*" which signals saw that, F10 puts all back.
import gi, json, os, sys
gi.require_version('Gtk', sys.argv[1]); gi.require_version('Gdk', sys.argv[1])
from gi.repository import Gdk, Gtk, GLib
V4 = sys.argv[1] == '4.0'
OLD = os.environ.get('OLD', 'old words')
win = Gtk.Window(title='Replace'); win.set_default_size(700, 600)
col = Gtk.Box(orientation=1, spacing=6)
add = col.append if V4 else (lambda w: col.pack_start(w, False, False, 0))
fields, dialogs, heard = {}, [], {}
def name(widget, label):
    if V4: widget.update_property([Gtk.AccessibleProperty.LABEL], [label])
    else: widget.get_accessible().set_name(label)
def text(widget):
    if isinstance(widget, Gtk.Entry): return widget.get_text()
    b = widget.get_buffer(); return b.get_text(b.get_start_iter(), b.get_end_iter(), False)
def put(widget, value): (widget if isinstance(widget, Gtk.Entry) else widget.get_buffer()).set_text(value)
def on_keys(widget, do):
    """`do` gets the name of the key and whether Ctrl is held, before the widget does. True keeps the key from it."""
    if V4:
        keys = Gtk.EventControllerKey(); keys.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
        keys.connect('key-pressed', lambda _, key, code, state: do(Gdk.keyval_name(key), bool(state & Gdk.ModifierType.CONTROL_MASK)))
        widget.add_controller(keys)
    else:
        widget.connect('key-press-event', lambda _, e: do(Gdk.keyval_name(e.keyval), bool(e.state & Gdk.ModifierType.CONTROL_MASK)))
def field(label, own=None, widget=None):
    f = widget or Gtk.Entry(); name(f, label); put(f, OLD); fields[label] = f; add(f)
    (f if isinstance(f, Gtk.Entry) else f.get_buffer()).connect('changed', lambda _: heard.update({label: text(f)}))
    if own: on_keys(f, lambda key, ctrl: ctrl and key == 'a' and (own(f), True)[1])
def on_focus(widget, do):
    if V4:
        focus = Gtk.EventControllerFocus(); focus.connect('enter', lambda _: do(widget)); widget.add_controller(focus)
    else: widget.connect('focus-in-event', lambda *_: (do(widget), False)[1])
def later(ms): return lambda f: GLib.timeout_add(ms, lambda: (f.select_region(0, -1), False)[1])
def moves_late(f): f.select_region(0, -1); GLib.timeout_add(100, lambda: (fields['Second'].grab_focus(), False)[1])
def opens(_):
    d = Gtk.Window(title='Everything', transient_for=win); d.set_default_size(300, 200)
    f = Gtk.Entry(); name(f, 'Filter'); d.filter = f
    d.set_child(f) if V4 else d.add(f)
    on_keys(d, control); dialogs.append(d)
    d.present() if V4 else d.show_all()
    f.grab_focus()
def control(key, _):
    if key == 'F9':
        changed = {label: text(f) for label, f in fields.items() if text(f) != OLD}
        if any(heard.get(label) == now for label, now in changed.items()): changed['*'] = 'changed'
        for d in dialogs:
            if text(d.filter): changed['Filter'] = text(d.filter)
            d.set_title('Replace ' + json.dumps(changed))
        win.set_title('Replace ' + json.dumps(changed))
    elif key == 'F10':
        while dialogs: dialogs.pop().destroy()
        for f in fields.values(): put(f, OLD)
        heard.clear(); rest.grab_focus(); win.set_title('Replace')
    else: return False
    return True
rest = Gtk.Button(label='Rest'); add(rest)
field('First'); field('Second')
area = Gtk.TextView(); area.set_size_request(-1, 60); field('Area', widget=area)
for ms in (30, 100, 200): field(f'Late{ms}', later(ms))
field('Kept', later(100))
on_focus(fields['Kept'], lambda f: GLib.timeout_add(20, lambda: (f.select_region(0, -1), False)[1]))
field('Moves', lambda _: fields['Second'].grab_focus()); field('MovesLate', moves_late); field('Opens', opens)
on_keys(win, control)
win.set_child(col) if V4 else win.add(col)
win.present() if V4 else win.show_all()
rest.grab_focus()
GLib.MainLoop().run()
