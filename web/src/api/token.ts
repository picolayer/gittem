const KEY = "gittem.token"

/** Reads `?token=` from the URL (saving it and stripping it), else localStorage. */
export function initToken(): string | null {
  const url = new URL(window.location.href)
  const fromUrl = url.searchParams.get("token")
  if (fromUrl) {
    localStorage.setItem(KEY, fromUrl)
    url.searchParams.delete("token")
    window.history.replaceState(
      window.history.state,
      "",
      url.pathname + url.search + url.hash
    )
    return fromUrl
  }
  return localStorage.getItem(KEY)
}

export function getToken(): string | null {
  return localStorage.getItem(KEY)
}

export function setToken(token: string) {
  localStorage.setItem(KEY, token.trim())
}

export function clearToken() {
  localStorage.removeItem(KEY)
}
