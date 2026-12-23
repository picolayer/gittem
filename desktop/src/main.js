// gittem desktop: a native window for the hub GUI, plus this machine's hub and node.
//
// On launch it connects to a hub already running on this machine. If there is none,
// it starts `gm hub` for a repository you pick and joins this machine as a node.
// Processes it started are stopped when the app quits; a hub you started yourself is left alone.

const { app, BrowserWindow, Menu, Tray, dialog, shell, nativeImage, session } = require("electron");
const { spawn } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");

const PORT = Number(process.env.GITTEM_PORT || 7420);
const HUB = `http://127.0.0.1:${PORT}`;
const TOKEN_FILE = path.join(os.homedir(), ".gittem", "hub.token");
const CONFIG_FILE = () => path.join(app.getPath("userData"), "config.json");

/** @type {BrowserWindow | null} */
let win = null;
/** @type {Tray | null} */
let tray = null;
/** @type {import("node:child_process").ChildProcess[]} */
const children = [];
/** Set once the app starts quitting, so children that exit then aren't reported as failures. */
let quitting = false;
let state = { owned: false, repo: null, error: null };

// ---------- config & paths ----------

function loadConfig() {
  try {
    return JSON.parse(fs.readFileSync(CONFIG_FILE(), "utf8"));
  } catch {
    return {};
  }
}

function saveConfig(cfg) {
  fs.mkdirSync(path.dirname(CONFIG_FILE()), { recursive: true });
  fs.writeFileSync(CONFIG_FILE(), JSON.stringify(cfg, null, 2));
}

/** The gm binary: bundled in the app, the repo's release build in dev, or GITTEM_GM. */
function gmPath() {
  const candidates = [
    process.env.GITTEM_GM,
    app.isPackaged ? path.join(process.resourcesPath, "bin", "gm") : null,
    path.join(__dirname, "..", "..", "target", "release", "gm"),
  ].filter(Boolean);
  return candidates.find((p) => fs.existsSync(p)) || "gm";
}

function readToken() {
  if (process.env.GITTEM_TOKEN) return process.env.GITTEM_TOKEN.trim();
  try {
    return fs.readFileSync(TOKEN_FILE, "utf8").trim();
  } catch {
    return null;
  }
}

// ---------- hub lifecycle ----------

/** "up" (hub answers and accepts the token), "auth" (answers, rejects token), "down". */
async function probe(token) {
  try {
    const res = await fetch(`${HUB}/api/hub`, {
      headers: token ? { authorization: `Bearer ${token}` } : {},
      signal: AbortSignal.timeout(1500),
    });
    if (res.ok) return "up";
    return res.status === 401 ? "auth" : "down";
  } catch {
    return "down";
  }
}

async function waitForHub(ms = 20000) {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    const token = readToken();
    if (token && (await probe(token)) === "up") return token;
    await new Promise((r) => setTimeout(r, 300));
  }
  throw new Error(`hub did not come up on ${HUB}`);
}

function start(args, label, env = {}) {
  const logDir = path.join(app.getPath("logs"));
  fs.mkdirSync(logDir, { recursive: true });
  const file = path.join(logDir, `${label}.log`);
  const log = fs.openSync(file, "a", 0o600);
  fs.chmodSync(file, 0o600); // one an earlier version made is readable by others
  const child = spawn(gmPath(), args, { stdio: ["ignore", log, log], env: { ...process.env, ...env } });
  child.on("exit", (code) => {
    const i = children.indexOf(child);
    if (i >= 0) children.splice(i, 1);
    if (!quitting && code !== 0) console.warn(`${label} exited with ${code}`);
  });
  children.push(child);
  return child;
}

function stopChildren() {
  for (const c of children.splice(0)) {
    try {
      c.kill("SIGTERM");
    } catch {}
  }
}

async function pickRepo(parent) {
  const res = await dialog.showOpenDialog(parent ?? undefined, {
    title: "Choose a repository for gittem",
    message: "gittem indexes this repository and runs jobs in it on this machine.",
    properties: ["openDirectory"],
    buttonLabel: "Use this repository",
  });
  return res.canceled ? null : res.filePaths[0];
}

/** Connect to a running hub, or start one (and this machine's node) for a repo. */
async function ensureHub({ forceRepo } = {}) {
  const status = await probe(readToken());
  if (status === "up" && !forceRepo) {
    state = { owned: false, repo: null, error: null };
    return readToken();
  }
  if (status === "auth" && !forceRepo) {
    throw new Error(
      `A hub is running on ${HUB} but rejects the token in ${TOKEN_FILE}. ` +
        `Set GITTEM_TOKEN to its token, or stop that hub.`,
    );
  }

  const cfg = loadConfig();
  let repo = forceRepo || cfg.repo;
  if (!repo || !fs.existsSync(repo)) repo = await pickRepo(win);
  if (!repo) throw new Error("No repository chosen.");
  saveConfig({ ...cfg, repo });

  stopChildren();
  start(["hub", "--listen", `127.0.0.1:${PORT}`, "--repo", repo], "hub");
  const token = await waitForHub();
  // In the environment: a command line shows in `ps`.
  start(["node", "--hub", HUB, "--workdir", repo], "node", { GITTEM_TOKEN: token });
  state = { owned: true, repo, error: null };
  return token;
}

// ---------- window ----------

function createWindow() {
  const mac = process.platform === "darwin";
  win = new BrowserWindow({
    width: 1440,
    height: 900,
    minWidth: 960,
    minHeight: 600,
    title: "gittem",
    show: false,
    ...(mac
      ? {
          titleBarStyle: "hiddenInset",
          trafficLightPosition: { x: 18, y: 26 },
          vibrancy: "under-window",
          visualEffectState: "active",
          backgroundColor: "#00000000",
        }
      : { backgroundColor: "#141414", autoHideMenuBar: true }),
    webPreferences: {
      preload: path.join(__dirname, "preload.js"),
      contextIsolation: true,
      sandbox: true,
      nodeIntegration: false,
      spellcheck: false,
    },
  });
  win.once("ready-to-show", () => win?.show());
  win.on("closed", () => (win = null));

  // Only the hub runs inside the window. Everything else opens in the browser.
  const isHub = (url) => url.startsWith(HUB + "/") || url === HUB;
  win.webContents.setWindowOpenHandler(({ url }) => {
    if (/^https?:/.test(url)) shell.openExternal(url);
    return { action: "deny" };
  });
  win.webContents.on("will-navigate", (e, url) => {
    if (isHub(url) || url.startsWith("data:")) return;
    e.preventDefault();
    if (/^https?:/.test(url)) shell.openExternal(url);
  });
  return win;
}

async function loadApp({ forceRepo } = {}) {
  if (!win) createWindow();
  try {
    const token = await ensureHub({ forceRepo });
    await win.loadURL(`${HUB}/?token=${encodeURIComponent(token)}`);
  } catch (err) {
    state.error = String(err?.message || err);
    await win.loadURL("data:text/html;charset=utf-8," + encodeURIComponent(errorPage(state.error)));
  }
  updateTray();
}

function errorPage(msg) {
  const esc = (s) => s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
  return `<!doctype html><meta name="color-scheme" content="dark light"><body style="margin:0;height:100vh;display:grid;place-items:center;font:14px -apple-system,system-ui;background:transparent;color:#ddd;-webkit-app-region:drag">
  <div style="max-width:520px;padding:28px;border-radius:14px;background:#1a1a1a;border:1px solid #ffffff1a">
  <div style="font-weight:600;font-size:16px;margin-bottom:8px">gittem couldn't connect to a hub</div>
  <div style="color:#999;line-height:1.5">${esc(msg)}</div>
  <div style="color:#777;margin-top:14px;font-size:12px">Use the gittem menu: <b>Hub → Choose repository…</b> or <b>Hub → Retry</b>.</div></div></body>`;
}

// ---------- menus & tray ----------

function hubMenuItems() {
  return [
    {
      label: state.error
        ? "Hub: not connected"
        : state.owned
          ? `Hub: running here · ${path.basename(state.repo)}`
          : `Hub: connected · ${HUB.replace("http://", "")}`,
      enabled: false,
    },
    { type: "separator" },
    { label: "Open gittem", click: showWindow },
    {
      label: "Choose repository…",
      click: async () => {
        const repo = await pickRepo(win);
        if (repo) loadApp({ forceRepo: repo });
      },
    },
    { label: "Retry", click: () => loadApp() },
    { label: "Open logs folder", click: () => shell.openPath(app.getPath("logs")) },
  ];
}

function updateTray() {
  if (!tray) return;
  tray.setToolTip(state.error ? "gittem · not connected" : "gittem · this machine is a node");
  tray.setContextMenu(
    Menu.buildFromTemplate([...hubMenuItems(), { type: "separator" }, { role: "quit", label: "Quit gittem" }]),
  );
  buildAppMenu();
}

function buildAppMenu() {
  const mac = process.platform === "darwin";
  Menu.setApplicationMenu(
    Menu.buildFromTemplate([
      ...(mac ? [{ role: "appMenu" }] : []),
      { role: "editMenu" },
      { label: "Hub", submenu: hubMenuItems() },
      {
        label: "View",
        submenu: [
          { role: "reload" },
          { role: "toggleDevTools" },
          { type: "separator" },
          { role: "resetZoom" },
          { role: "zoomIn" },
          { role: "zoomOut" },
          { type: "separator" },
          { role: "togglefullscreen" },
        ],
      },
      { role: "windowMenu" },
      {
        role: "help",
        submenu: [
          { label: "gittem.com", click: () => shell.openExternal("https://gittem.com") },
          { label: "Source on GitHub", click: () => shell.openExternal("https://github.com/picolayer/gittem") },
        ],
      },
    ]),
  );
}

function showWindow() {
  if (!win) loadApp();
  else {
    if (win.isMinimized()) win.restore();
    win.show();
    win.focus();
  }
}

function createTray() {
  const icon = nativeImage.createFromPath(path.join(__dirname, "..", "assets", "trayTemplate.png"));
  if (icon.isEmpty()) return;
  icon.setTemplateImage(true);
  tray = new Tray(icon);
  tray.on("click", () => tray?.popUpContextMenu());
}

// ---------- app ----------

// Tests run a separate instance with its own data dir, so they don't collide with yours.
if (process.env.GITTEM_USER_DATA) app.setPath("userData", process.env.GITTEM_USER_DATA);

if (!app.requestSingleInstanceLock()) {
  app.quit();
} else {
  app.setName("gittem");
  app.on("second-instance", showWindow);
  app.whenReady().then(() => {
    // The GUI needs no device permissions. It shows notifications once they are on in Settings.
    session.defaultSession.setPermissionRequestHandler((_wc, perm, cb, details) =>
      cb(perm === "notifications" && details.requestingUrl.startsWith(`${HUB}/`)),
    );
    if (process.platform === "darwin" && !app.isPackaged) {
      const dock = nativeImage.createFromPath(path.join(__dirname, "..", "build", "icon.png"));
      if (!dock.isEmpty()) app.dock?.setIcon(dock);
    }
    createTray();
    buildAppMenu();
    loadApp();
  });
  app.on("activate", showWindow);
  // Keep running in the tray on macOS so this machine stays a node.
  app.on("window-all-closed", () => {
    if (process.platform !== "darwin") app.quit();
  });
  app.on("before-quit", () => {
    quitting = true;
    stopChildren();
  });
}
