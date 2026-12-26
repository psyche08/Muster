// Shows the fixture page in an Electron window without taking the
// foreground. AX_FIXTURE_URL is the harness's loopback page.
const { app, BrowserWindow } = require("electron");
app.whenReady().then(() => {
  const window = new BrowserWindow({ width: 900, height: 760, show: false });
  window.loadURL(process.env.AX_FIXTURE_URL);
  window.once("ready-to-show", () => window.showInactive());
});
app.on("window-all-closed", () => app.quit());
