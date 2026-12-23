// Runs inside KWin 6. Tells Skyplane which windows there are and where the pointer is.
// Skyplane puts in the two names below.
const bus = OWN_BUS_NAME;
const ownProcess = OWN_PROCESS;

// Calls `action` soon, and only once for all requests until then.
function soon(milliseconds, action) {
    const timer = new QTimer();
    timer.singleShot = true;
    timer.interval = milliseconds;
    timer.timeout.connect(action);
    return () => {
        if (!timer.active) {
            timer.start();
        }
    };
}

function report(method, value) {
    callDBus(bus, "/io/github/theoneand33/Skyplane/Desktop", "io.github.theoneand33.Skyplane.Desktop", method, JSON.stringify(value));
}

function rectangle(from) {
    return { x: from.x, y: from.y, width: from.width, height: from.height };
}

function describe(window) {
    return {
        id: String(window.internalId),
        appId: String(window.desktopFileName || window.resourceClass),
        title: String(window.caption),
        pid: window.pid,
        content: rectangle(window.clientGeometry),
    };
}

function isVisible(window) {
    const here = window.desktops.length === 0 || window.desktops.includes(workspace.currentDesktop);
    return here && !window.minimized && !window.hidden && !window.deleted && window.pid !== ownProcess;
}

const reportDesktop = soon(20, () => {
    const front = workspace.activeWindow;
    report("Desktop", {
        screens: workspace.screens.map((screen) => ({
            bounds: rectangle(screen.geometry),
            scale: screen.devicePixelRatio,
        })),
        windows: workspace.stackingOrder.filter(isVisible).map(describe),
        front: front ? String(front.internalId) : null,
    });
});
const reportPointer = soon(4, () => report("Pointer", [workspace.cursorPos.x, workspace.cursorPos.y]));

function follow(window) {
    // Keeps Skyplane's own bar and drawings out of the pictures, where KWin can do that.
    if (window.pid === ownProcess && "excludeFromCapture" in window) {
        window.excludeFromCapture = true;
    }
    for (const change of ["captionChanged", "clientGeometryChanged", "minimizedChanged", "desktopsChanged", "desktopFileNameChanged"]) {
        if (window[change]) {
            window[change].connect(reportDesktop);
        }
    }
}

workspace.stackingOrder.forEach(follow);
workspace.windowAdded.connect((window) => {
    follow(window);
    reportDesktop();
});
for (const change of ["windowRemoved", "windowActivated", "currentDesktopChanged", "screensChanged", "stackingOrderChanged"]) {
    if (workspace[change]) {
        workspace[change].connect(reportDesktop);
    }
}
workspace.cursorPosChanged.connect(reportPointer);
reportDesktop();
reportPointer();
