// Runs inside KWin 6. Brings one window to the front. Cloudglide puts in its id.
const wanted = workspace.stackingOrder.find((window) => String(window.internalId) === WINDOW_ID);
if (wanted) {
    wanted.minimized = false;
    if (wanted.desktops.length > 0 && !wanted.desktops.includes(workspace.currentDesktop)) {
        workspace.currentDesktop = wanted.desktops[0];
    }
    workspace.activeWindow = wanted;
}
