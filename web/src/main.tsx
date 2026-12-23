import { StrictMode } from "react"
import { createRoot } from "react-dom/client"

import "./index.css"
import App from "./App.tsx"
import { initToken } from "@/api/token"
import { ThemeProvider } from "@/components/theme-provider.tsx"

// Inside the Electron shell the preload exposes window.gittemDesktop; style the window for it.
const desktop = window.gittemDesktop
if (desktop) {
  document.documentElement.classList.add(
    "desktop",
    `platform-${desktop.platform}`
  )
}

// Before anything renders: a page asks the hub as soon as it shows.
initToken()

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <ThemeProvider defaultTheme="dark" storageKey="gittem.theme">
      <App />
    </ThemeProvider>
  </StrictMode>
)
