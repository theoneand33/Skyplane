// Runs inside KWin 6. Changes one window. Skyplane puts in its id and what to change.
const wanted = workspace.stackingOrder.find((window) => String(window.internalId) === WINDOW_ID);
const change = CHANGE;
if (wanted && change === "maximize" && wanted.maximizable) {
    wanted.setMaximize(true, true);
} else if (wanted && change === "restore" && wanted.maximizable) {
    wanted.setMaximize(false, false);
} else if (wanted && change === "minimize" && wanted.minimizable) {
    wanted.minimized = true;
} else if (wanted && change === "close" && wanted.closeable) {
    wanted.closeWindow();
}
