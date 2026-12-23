import { create } from "zustand"

const HIDE_TESTS = "gittem.hideTests"
const SHOW_PREVIEWS = "gittem.showPreviews"
const NOTIFY = "gittem.notify"

interface Prefs {
  /** Leave test files out of the code views (symbols, files, graph). */
  hideTests: boolean
  setHideTests: (v: boolean) => void
  /**
   * Show preview pages (sample data) in the sidebar, and roadmap-only controls on real pages.
   * Off by default, so everything on screen works.
   */
  showPreviews: boolean
  setShowPreviews: (v: boolean) => void
  /** Show desktop notifications for what is urgent in the inbox. */
  notify: boolean
  setNotify: (v: boolean) => void
}

export const usePrefs = create<Prefs>((set) => ({
  hideTests: localStorage.getItem(HIDE_TESTS) === "1",
  setHideTests: (v) => {
    localStorage.setItem(HIDE_TESTS, v ? "1" : "0")
    set({ hideTests: v })
  },
  showPreviews: localStorage.getItem(SHOW_PREVIEWS) === "1",
  setShowPreviews: (v) => {
    localStorage.setItem(SHOW_PREVIEWS, v ? "1" : "0")
    set({ showPreviews: v })
  },
  notify: localStorage.getItem(NOTIFY) === "1",
  setNotify: (v) => {
    localStorage.setItem(NOTIFY, v ? "1" : "0")
    set({ notify: v })
  },
}))

export const useShowPreviews = () => usePrefs((s) => s.showPreviews)
