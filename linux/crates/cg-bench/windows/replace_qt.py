# argv: widgets or quick. What each field does with Ctrl+A is told in ../src/stages/replace.rs. F9 tells what is in them,
# and under "*" which signals saw that, F10 puts all back. Calls the C++ libraries of Qt 6 directly (x86-64 and ARM64), so it needs no headers and no bindings.
import ctypes, json, os, signal, sys, time
signal.signal(signal.SIGINT, signal.SIG_DFL)
core, gui, widgets = (ctypes.CDLL(f'libQt6{name}.so.6', ctypes.RTLD_GLOBAL) for name in ('Core', 'Gui', 'Widgets'))
P, I = ctypes.c_void_p, ctypes.c_int
kept = []
def call(lib, symbol, *args, returns=None):
    f = getattr(lib, symbol); f.restype = returns
    return f(*args)
def new(lib, constructor, *args):
    """Room for a C++ object that lives as long as this program."""
    room = ctypes.create_string_buffer(512); kept.append(room)
    call(lib, constructor, room, *args)
    return P(ctypes.addressof(room))
class QString(ctypes.Structure):
    # Has a destructor in C++, so functions return it through a pointer that comes first.
    _fields_ = [('d', P), ('letters', P), ('size', ctypes.c_ssize_t)]
def string(value):
    raw = value.encode(); made = QString()
    call(core, '_ZN7QString8fromUtf8E14QByteArrayView', ctypes.byref(made), ctypes.c_ssize_t(len(raw)), raw)
    kept.append(made)
    return ctypes.byref(made)
argc, argv = I(2), (ctypes.c_char_p * 3)(b'replace', os.environ.get('OLD', 'old words').encode(), None)

if sys.argv[1] == 'quick':
    qml = ctypes.CDLL('libQt6Qml.so.6')
    new(gui, '_ZN15QGuiApplicationC1ERiPPci', ctypes.byref(argc), argv, I(0x060000))
    engine = new(qml, '_ZN21QQmlApplicationEngineC1EP7QObject', None)
    call(qml, '_ZN21QQmlApplicationEngine4loadERK7QString', engine, string(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'replace_qt.qml')))
    sys.exit(call(gui, '_ZN15QGuiApplication4execEv', returns=I))

new(widgets, '_ZN12QApplicationC1ERiPPci', ctypes.byref(argc), argv, I(0x060000))
OLD = os.environ.get('OLD', 'old words')
KEY_PRESS, FOCUS_IN, CTRL, F9, F10 = 6, 8, 0x04000000, 0x01000038, 0x01000039
fields, does, on_focus, dialogs, timers, heard = {}, {}, {}, [], [], {}
def widget(kind, parent, y, height=28):
    made = new(widgets, f'_ZN{kind}C1EP7QWidget', parent)
    call(widgets, '_ZN7QWidget11setGeometryERK5QRect', made, (I * 4)(10, y, 509, y + height - 1))
    return made
def name(of, label): call(widgets, '_ZN7QWidget17setAccessibleNameERK7QString', of, string(label))
def title(of, value): call(widgets, '_ZN7QWidget14setWindowTitleERK7QString', of, string(value))
def focus(on): call(widgets, '_ZN7QWidget8setFocusEN2Qt11FocusReasonE', on, I(7))
def select(line): call(widgets, '_ZN9QLineEdit9selectAllEv', line)
def is_area(label): return label == 'Area'
def text(of, area=False):
    read = QString()
    if area:
        document = P(call(widgets, '_ZNK14QPlainTextEdit8documentEv', of, returns=P))
        call(gui, '_ZNK13QTextDocument11toPlainTextEv', ctypes.byref(read), document)
    else: call(widgets, '_ZNK9QLineEdit4textEv', ctypes.byref(read), of)
    return ctypes.string_at(read.letters, read.size * 2).decode('utf-16-le') if read.size else ''
def put(of, value, area=False):
    call(widgets, '_ZN14QPlainTextEdit12setPlainTextERK7QString' if area else '_ZN9QLineEdit7setTextERK7QString', of, string(value))
def after(ms, do): timers.append((time.monotonic() + ms / 1000, do))
def later(ms): return lambda f: after(ms, lambda: select(f))
def moves_late(f): select(f); after(100, lambda: focus(fields['Second']))
def hears(line):
    """A hidden line for each signal of `line`, which gets the text that the signal tells."""
    made = {}
    for signal_name in ('textChanged', 'textEdited'):
        made[signal_name] = new(widgets, '_ZN9QLineEditC1EP7QWidget', None)
        connection = ctypes.create_string_buffer(16)
        call(core, '_ZN7QObject7connectEPKS_PKcS1_S3_N2Qt14ConnectionTypeE', connection, line, f'2{signal_name}(QString)'.encode(),
             made[signal_name], b'1setText(QString)', I(0))
    return made
def window(width, height, parent=None):
    made = new(widgets, '_ZN7QDialogC1EP7QWidget6QFlagsIN2Qt10WindowTypeEE', parent, I(0))
    call(widgets, '_ZN7QWidget11setGeometryERK5QRect', made, (I * 4)(100, 60, 99 + width, 59 + height))
    return made
def opens(_):
    dialog = window(520, 60, win); title(dialog, 'Everything')
    line = widget('9QLineEdit', dialog, 10); name(line, 'Filter'); listen(line); dialogs.append((dialog, line))
    call(widgets, '_ZN7QWidget4showEv', dialog); focus(line)
def tell():
    changed = {label: text(f, is_area(label)) for label, f in fields.items()}
    changed = {label: now for label, now in changed.items() if now != OLD}
    changed.update({'Filter': text(line) for _, line in dialogs if text(line)})
    saw = [name for name in ('textChanged', 'textEdited') if any(label in heard and text(heard[label][name]) == now for label, now in changed.items())]
    if saw: changed['*'] = ' '.join(saw)
    for each in [win, *(dialog for dialog, _ in dialogs)]: title(each, 'Replace ' + json.dumps(changed))
def reset():
    while dialogs: call(widgets, '_ZN7QWidget4hideEv', dialogs.pop()[0])
    for label, f in fields.items(): put(f, OLD, is_area(label))
    for lines in heard.values():
        for line in lines.values(): put(line, '')
    focus(rest); title(win, 'Replace')

@ctypes.CFUNCTYPE(ctypes.c_bool, P, P, P)
def filters(_, watched, event):
    kind = ctypes.c_uint16.from_address(event + 8).value
    if kind == FOCUS_IN and watched in on_focus: on_focus[watched](P(watched))
    if kind != KEY_PRESS: return False
    # QEvent, the device, the time, then the modifiers, the text and the key.
    held, key = ctypes.c_uint32.from_address(event + 32).value, I.from_address(event + 64).value
    if key == F9: tell()
    elif key == F10: reset()
    elif key == ord('A') and held & CTRL and watched in does: does[watched](P(watched))
    else: return False
    return True
# A QObject whose virtual eventFilter is the function above.
ears = new(core, '_ZN7QObjectC1EPS_', None)
theirs = ctypes.cast(ctypes.addressof(P.in_dll(core, '_ZTV7QObject')), ctypes.POINTER(P))
table = (P * 14)(*theirs[:14]); kept.append(table)
table[theirs[:14].index(ctypes.cast(core._ZN7QObject11eventFilterEPS_P6QEvent, P).value)] = ctypes.cast(filters, P).value
P.from_address(ears.value).value = ctypes.addressof(table) + 16
def listen(to): call(core, '_ZN7QObject18installEventFilterEPS_', to, ears)

win = window(700, 600)
rest = widget('11QPushButton', win, 5); name(rest, 'Rest'); listen(rest)
y = 40
for label, own in [('First', None), ('Second', None), ('Area', None), ('Late30', later(30)), ('Late100', later(100)),
                   ('Late200', later(200)), ('Kept', later(100)), ('Moves', lambda _: focus(fields['Second'])),
                   ('MovesLate', moves_late), ('Opens', opens)]:
    height = 60 if is_area(label) else 28
    f = fields[label] = widget('14QPlainTextEdit' if is_area(label) else '9QLineEdit', win, y, height)
    name(f, label); listen(f); y += height + 8
    if not is_area(label): heard[label] = hears(f)
    if own: does[f.value] = own
on_focus[fields['Kept'].value] = later(20)
reset()
call(widgets, '_ZN7QWidget4showEv', win); focus(rest)
while True:
    call(core, '_ZN16QCoreApplication13processEventsE6QFlagsIN10QEventLoop17ProcessEventsFlagEE', I(0))
    now = time.monotonic()
    due = [timer for timer in timers if timer[0] <= now]
    for timer in due: timers.remove(timer); timer[1]()
    time.sleep(.001)
