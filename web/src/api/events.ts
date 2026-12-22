import { getToken } from "./token"

export interface EventStreamHandlers {
  open: () => void
  /** One event: its name and its data, as the hub sent it. */
  event: (kind: string, data: string) => void
  /** The stream ended or never opened. Not called after `close()`. */
  end: () => void
}

/** Splits a server-sent event stream's text into events. Call it with each piece as it arrives. */
export function eventParser(emit: (kind: string, data: string) => void) {
  let rest = ""
  return (text: string) => {
    const blocks = (rest + text).split(/\r?\n\r?\n/)
    rest = blocks.pop() ?? ""
    for (const block of blocks) {
      let kind = "message"
      const data: string[] = []
      for (const line of block.split(/\r?\n/)) {
        // A line that starts with a colon is a comment: the hub's keep-alive.
        const at = line.indexOf(":")
        if (at <= 0) continue
        const value = line.slice(at + 1).replace(/^ /, "")
        if (line.startsWith("event:")) kind = value
        else if (line.startsWith("data:")) data.push(value)
      }
      if (data.length) emit(kind, data.join("\n"))
    }
  }
}

/**
 * The hub's event stream. Read with `fetch`, not `EventSource`, which can't send a header and
 * would put the token in the URL, where devtools and any proxy on the way log it.
 */
export function openEventStream(handlers: EventStreamHandlers): {
  close: () => void
} {
  const abort = new AbortController()
  const read = async () => {
    const token = getToken()
    const res = await fetch("/api/events", {
      headers: {
        Accept: "text/event-stream",
        ...(token ? { Authorization: `Bearer ${token}` } : {}),
      },
      cache: "no-store",
      signal: abort.signal,
    })
    if (!res.ok || !res.body) return
    handlers.open()
    const reader = res.body.pipeThrough(new TextDecoderStream()).getReader()
    const parse = eventParser((kind, data) => {
      if (!abort.signal.aborted) handlers.event(kind, data)
    })
    for (;;) {
      const { done, value } = await reader.read()
      if (done) return
      parse(value)
    }
  }
  const ended = () => {
    if (!abort.signal.aborted) handlers.end()
  }
  // A connection that breaks rejects, one the hub closes resolves: both end the stream.
  read().then(ended, ended)
  return { close: () => abort.abort() }
}
