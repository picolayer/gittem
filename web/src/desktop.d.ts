export {}

declare global {
  interface Window {
    /** Exposed by the Electron preload when the GUI runs inside the gittem desktop app. */
    gittemDesktop?: {
      platform: "darwin" | "win32" | "linux"
    }
  }
}
