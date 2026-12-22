// Runs inside KWin 6 after Cloudglide's bar has let go of the keyboard. Gives it to the window the
// user was in, unless they have already gone to another one. Cloudglide puts in its process.
const ownProcess = OWN_PROCESS;
const active = workspace.activeWindow;
if (!active || active.pid === ownProcess) {
    const isHere = (window) => window.desktops.length === 0 || window.desktops.includes(workspace.currentDesktop);
    const isUsable = (window) => window.normalWindow && !window.minimized && window.pid !== ownProcess && isHere(window);
    const last = workspace.stackingOrder.filter(isUsable).pop();
    if (last) {
        workspace.activeWindow = last;
    }
}
