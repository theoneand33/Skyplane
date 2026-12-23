// Runs inside GNOME Shell. Tells Skyplane which windows there are and where the pointer is, but only
// while Skyplane asks for it. It stays on at the lock screen so that Skyplane sees the lock.

import Gio from "gi://Gio";
import GLib from "gi://GLib";
import Meta from "gi://Meta";
import Shell from "gi://Shell";

import * as Main from "resource:///org/gnome/shell/ui/main.js";
import { Extension } from "resource:///org/gnome/shell/extensions/extension.js";

const INTERFACE = `
<node>
  <interface name="io.github.theoneand33.Skyplane.Shell">
    <method name="Follow"><arg type="u" direction="in" name="process"/></method>
    <method name="Unfollow"/>
    <method name="Activate"><arg type="s" direction="in" name="window"/></method>
  </interface>
</node>`;
const PATH = "/io/github/theoneand33/Skyplane/Shell";

/// What asks for passwords inside the shell is no window. It is reported as one, which Skyplane knows.
const PROMPT = "org.gnome.Shell.SystemPrompt";
const PROMPTS = Shell.ActionMode.SYSTEM_MODAL | Shell.ActionMode.LOCK_SCREEN | Shell.ActionMode.UNLOCK_SCREEN;

const TYPES = [Meta.WindowType.NORMAL, Meta.WindowType.DIALOG, Meta.WindowType.MODAL_DIALOG, Meta.WindowType.UTILITY];
const WINDOW_CHANGES = ["notify::title", "notify::minimized", "position-changed", "size-changed", "workspace-changed", "unmanaged"];

function rectangle({ x, y, width, height }) {
    return { x, y, width, height };
}

function appId(window) {
    const app = Shell.WindowTracker.get_default().get_window_app(window)?.get_id() ?? "";
    // The shell makes up an id for a window that no installed application owns.
    const known = app.endsWith(".desktop") ? app.slice(0, -".desktop".length) : null;
    return known ?? window.get_gtk_application_id() ?? window.get_wm_class() ?? "";
}

function callSkyplane(name, method, report) {
    Gio.DBus.session.call(
        name, "/io/github/theoneand33/Skyplane/Desktop", "io.github.theoneand33.Skyplane.Desktop", method, report,
        null, Gio.DBusCallFlags.NO_AUTO_START, -1, null, null);
}

/// Reports to one program until it leaves the bus or says so.
class Follower {
    constructor(name, process) {
        this._name = name;
        this._process = process;
        this._timers = new Map();
        this._tracker = global.backend.get_cursor_tracker?.() ?? Meta.CursorTracker.get_for_display(global.display);

        const reportDesktop = () => this._soon("Desktop", 20, () => this._desktop());
        const reportPointer = () => this._soon("Pointer", 4, () => global.get_pointer().slice(0, 2));
        const follow = (window) => {
            for (const change of WINDOW_CHANGES) {
                window.connectObject(change, reportDesktop, this);
            }
            if (window.get_pid() === process) {
                window.make_above();
                window.stick();
            }
            reportDesktop();
        };
        global.display.connectObject(
            "notify::focus-window", reportDesktop,
            "restacked", reportDesktop,
            "window-created", (_, window) => follow(window),
            this);
        global.workspace_manager.connectObject("active-workspace-changed", reportDesktop, this);
        // It changes when the shell itself takes the keys.
        global.stage.connectObject("notify::key-focus", reportDesktop, this);
        Main.layoutManager.connectObject("monitors-changed", reportDesktop, this);
        Main.sessionMode.connectObject("updated", reportDesktop, this);
        this._tracker.connectObject("position-invalidated", reportPointer, this);
        this._tracker.track_position?.();
        global.get_window_actors().forEach((actor) => follow(actor.meta_window));
        reportDesktop();
        reportPointer();
    }

    stop() {
        this._tracker.untrack_position?.();
        const followed = [this._tracker, global.display, global.workspace_manager, global.stage, Main.layoutManager, Main.sessionMode];
        for (const source of followed.concat(global.get_window_actors().map((actor) => actor.meta_window))) {
            source.disconnectObject(this);
        }
        this._timers.forEach((timer) => GLib.source_remove(timer));
        this._timers.clear();
    }

    /// Reports once for all requests until then.
    _soon(method, milliseconds, value) {
        if (this._timers.has(method)) {
            return;
        }
        this._timers.set(method, GLib.timeout_add(GLib.PRIORITY_DEFAULT, milliseconds, () => {
            this._timers.delete(method);
            callSkyplane(this._name, method, new GLib.Variant("(s)", [JSON.stringify(value())]));
            return GLib.SOURCE_REMOVE;
        }));
    }

    _desktop() {
        const workspace = global.workspace_manager.get_active_workspace();
        const isVisible = (window) => TYPES.includes(window.get_window_type()) && !window.minimized &&
            window.located_on_workspace(workspace) && window.get_pid() !== this._process;
        const windows = global.get_window_actors().map((actor) => actor.meta_window).filter(isVisible).map((window) => ({
            id: String(window.get_id()),
            appId: appId(window),
            title: window.get_title() ?? "",
            pid: window.get_pid(),
            content: rectangle(window.frame_rect_to_client_rect(window.get_frame_rect())),
        }));
        const focused = global.display.focus_window;
        let front = focused ? String(focused.get_id()) : null;
        if (Main.actionMode & PROMPTS) {
            const { width, height } = global.stage;
            windows.push({ id: "prompt", appId: PROMPT, title: "", pid: null, content: { x: 0, y: 0, width, height } });
            front = "prompt";
        }
        // The main screen comes first.
        const { monitors, primaryIndex } = Main.layoutManager;
        const ordered = [...monitors].sort((a, b) => Number(b.index === primaryIndex) - Number(a.index === primaryIndex));
        const screens = ordered.map((monitor) => ({
            bounds: rectangle(monitor),
            scale: global.display.get_monitor_scale(monitor.index),
        }));
        return { screens, windows, front };
    }
}

export default class Skyplane extends Extension {
    enable() {
        this._followers = new Map();
        this._object = Gio.DBusExportedObject.wrapJSObject(INTERFACE, this);
        this._object.export(Gio.DBus.session, PATH);
    }

    disable() {
        // Some versions of the shell also do this for a moment when another extension is turned off.
        for (const name of [...this._followers.keys()]) {
            this._unfollow(name);
            callSkyplane(name, "Ended", null);
        }
        this._object.unexport();
        this._object = null;
        this._followers = null;
    }

    FollowAsync([process], invocation) {
        const name = invocation.get_sender();
        this._unfollow(name);
        const gone = () => this._unfollow(name);
        const watch = Gio.bus_watch_name(Gio.BusType.SESSION, name, Gio.BusNameWatcherFlags.NONE, null, gone);
        this._followers.set(name, { follower: new Follower(name, process), watch });
        invocation.return_value(null);
    }

    UnfollowAsync(_, invocation) {
        this._unfollow(invocation.get_sender());
        invocation.return_value(null);
    }

    Activate(id) {
        const window = global.get_window_actors().map((actor) => actor.meta_window).find((own) => String(own.get_id()) === id);
        if (window) {
            Main.activateWindow(window);
        }
    }

    _unfollow(name) {
        const entry = this._followers.get(name);
        if (entry) {
            this._followers.delete(name);
            Gio.bus_unwatch_name(entry.watch);
            entry.follower.stop();
        }
    }
}
