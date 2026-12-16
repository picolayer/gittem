// Dev runs use node_modules' stock Electron.app, so macOS shows "Electron" and its atom icon in
// the Dock, Cmd-Tab and Activity Monitor (app.setName can't change those). This renames that
// bundle to gittem and gives it our icon. Dev only; packaged builds get both from electron-builder.
// Runs before `pnpm start`; a reinstall of electron undoes it, and the next start redoes it.
const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");

if (process.platform !== "darwin") process.exit(0);
const bin = require("electron"); // .../Electron.app/Contents/MacOS/Electron
const contents = path.dirname(path.dirname(bin));
const plist = path.join(contents, "Info.plist");
const icns = path.join(contents, "Resources", "electron.icns");
const png = path.join(__dirname, "..", "build", "icon.png");
const stamp = path.join(contents, ".gittem-brand");
const want = `${fs.statSync(png).mtimeMs}`;
if (fs.existsSync(stamp) && fs.readFileSync(stamp, "utf8") === want) process.exit(0);

const pb = (cmd) => execFileSync("/usr/libexec/PlistBuddy", ["-c", cmd, plist]);
pb("Set :CFBundleName gittem");
try { pb("Set :CFBundleDisplayName gittem"); } catch { pb("Add :CFBundleDisplayName string gittem"); }

// icon.png (1024) -> iconset -> icns, with the system's sips and iconutil.
const set = fs.mkdtempSync(path.join(os.tmpdir(), "gittem-icon-")) + "/icon.iconset";
fs.mkdirSync(set);
for (const s of [16, 32, 128, 256, 512]) {
  for (const [scale, px] of [["", s], ["@2x", s * 2]]) {
    execFileSync("sips", ["-z", `${px}`, `${px}`, png, "--out", path.join(set, `icon_${s}x${s}${scale}.png`)], { stdio: "ignore" });
  }
}
execFileSync("iconutil", ["-c", "icns", set, "-o", icns]);
fs.rmSync(path.dirname(set), { recursive: true, force: true });
// Make Launch Services and the Dock pick up the new name and icon.
execFileSync("touch", [path.dirname(contents)]);
try {
  execFileSync("/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister", ["-f", path.dirname(contents)]);
} catch {}
fs.writeFileSync(stamp, want);
console.log("branded dev Electron.app as gittem");
