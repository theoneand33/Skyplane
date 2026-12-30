// The fields of replace_qt.py in Qt Quick.
import QtQuick
import QtQuick.Controls.Basic

Window {
    id: win
    width: 700; height: 640; visible: true; title: "Replace"
    readonly property string old: Qt.application.arguments[1]
    readonly property var fields: [first, second, area, late30, late100, late200, kept, moves, movesLate, opens]

    property var heard: ({})

    function reset() {
        dialog.visible = false
        filter.text = ""
        for (const field of fields) field.text = old
        heard = {}
        rest.forceActiveFocus()
        win.title = "Replace"
    }
    function tell() {
        const changed = {}
        for (const field of fields) if (field.text !== old) changed[field.Accessible.name] = field.text
        const saw = ["textChanged", "textEdited"].filter(name =>
            fields.some(field => field.Accessible.name in changed && heard[field.Accessible.name + name] === field.text))
        if (saw.length) changed["*"] = saw.join(" ")
        if (filter.text) changed.Filter = filter.text
        win.title = dialog.title = "Replace " + JSON.stringify(changed)
    }
    function after(ms, action) { timer.createObject(win, { interval: ms, action: action }) }
    // Whether the key is one that the window or the field `own` handles by itself.
    function handle(event, field, own) {
        if (event.key === Qt.Key_F9) tell()
        else if (event.key === Qt.Key_F10) reset()
        else if (own && event.key === Qt.Key_A && event.modifiers & Qt.ControlModifier) own(field)
        else return
        event.accepted = true
    }

    Component {
        id: timer
        Timer { property var action; running: true; onTriggered: { action(); destroy() } }
    }
    component Line: TextField {
        id: line
        property var own: null
        width: 500; selectByMouse: true
        onTextChanged: win.heard[Accessible.name + "textChanged"] = text
        onTextEdited: win.heard[Accessible.name + "textEdited"] = text
        Keys.priority: Keys.BeforeItem
        Keys.onPressed: event => win.handle(event, line, own)
    }
    component Late: Line {
        property int ms
        own: field => win.after(ms, () => field.selectAll())
    }

    Column {
        x: 10; y: 5; spacing: 8
        Button { id: rest; text: "Rest"; Keys.onPressed: event => win.handle(event, rest, null) }
        Line { id: first; Accessible.name: "First" }
        Line { id: second; Accessible.name: "Second" }
        TextArea {
            id: area
            width: 500; height: 60; Accessible.name: "Area"
            onTextChanged: win.heard["AreatextChanged"] = text
            Keys.priority: Keys.BeforeItem
            Keys.onPressed: event => win.handle(event, area, null)
        }
        Late { id: late30; ms: 30; Accessible.name: "Late30" }
        Late { id: late100; ms: 100; Accessible.name: "Late100" }
        Late { id: late200; ms: 200; Accessible.name: "Late200" }
        Late { id: kept; ms: 100; Accessible.name: "Kept"; onActiveFocusChanged: if (activeFocus) win.after(20, () => kept.selectAll()) }
        Line { id: moves; Accessible.name: "Moves"; own: () => second.forceActiveFocus() }
        Line {
            id: movesLate
            Accessible.name: "MovesLate"
            own: field => { field.selectAll(); win.after(100, () => second.forceActiveFocus()) }
        }
        Line { id: opens; Accessible.name: "Opens"; own: () => { dialog.title = "Everything"; dialog.visible = true; dialog.requestActivate(); filter.forceActiveFocus() } }
    }
    Window {
        id: dialog
        width: 520; height: 60; transientParent: win; flags: Qt.Dialog
        Line { id: filter; x: 10; y: 10; Accessible.name: "Filter" }
    }
    Component.onCompleted: reset()
}
