// Renders brand SVGs to PNGs with Electron's own Chromium (no other tools needed).
// Run: pnpm icons
const { app, BrowserWindow } = require("electron");
const fs = require("node:fs");
const path = require("node:path");

const brand = path.join(__dirname, "..", "..", "brand");
const CANVAS = 1024;
const jobs = [
  { svg: "icon.svg", out: "build/icon.png", size: 1024 },
  { svg: "glyph.svg", out: "assets/trayTemplate.png", size: 18, color: "#000" },
  { svg: "glyph.svg", out: "assets/trayTemplate@2x.png", size: 36, color: "#000" },
];

app.disableHardwareAcceleration();
app.whenReady().then(async () => {
  const win = new BrowserWindow({
    width: CANVAS, height: CANVAS, show: false, transparent: true, frame: false,
    useContentSize: true, webPreferences: { offscreen: true },
  });
  await win.loadURL("data:text/html,<body style='margin:0;background:transparent;overflow:hidden'><img id=i width=1024 height=1024 style='display:block'></body>");
  for (const j of jobs) {
    let svg = fs.readFileSync(path.join(brand, j.svg), "utf8");
    if (j.color) svg = svg.replaceAll("currentColor", j.color);
    const src = "data:image/svg+xml;base64," + Buffer.from(svg).toString("base64");
    await win.webContents.executeJavaScript(
      `new Promise(r => { const i = document.getElementById('i'); i.onload = () => requestAnimationFrame(() => setTimeout(r, 100)); i.src = ${JSON.stringify(src)}; })`,
    );
    const img = await win.webContents.capturePage({ x: 0, y: 0, width: CANVAS, height: CANVAS });
    const out = path.join(__dirname, "..", j.out);
    fs.writeFileSync(out, img.resize({ width: j.size, height: j.size, quality: "best" }).toPNG());
    console.log("wrote", j.out);
  }
  app.quit();
});
