const { app, BrowserWindow } = require('electron')
app.whenReady().then(() => new BrowserWindow({ width: 900, height: 700 }).loadFile('../replace.html'))
