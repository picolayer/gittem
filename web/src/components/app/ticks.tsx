import { Fragment } from "react"

/** Plain text with `**bold**` shown bold. */
function Bold({ text }: { text: string }) {
  const parts = text.split("**")
  if (parts.length % 2 === 0) return <>{text}</>
  return (
    <>
      {parts.map((p, i) =>
        i % 2 === 1 ? (
          <strong key={i} className="font-semibold">
            {p}
          </strong>
        ) : (
          <Fragment key={i}>{p}</Fragment>
        )
      )}
    </>
  )
}

/**
 * Hub text as the CLI and agents read it, with `code` in backticks and `**bold**`, shown as code
 * spans and bold. Anything else stays as written.
 */
export function Ticks({ text }: { text: string }) {
  const parts = text.split("`")
  // An odd count of backticks: one isn't closed, so show the text as it is.
  if (parts.length % 2 === 0) return <Bold text={text} />
  return (
    <>
      {parts.map((p, i) =>
        i % 2 === 1 ? (
          <code
            key={i}
            className="rounded bg-muted px-1 py-px font-mono text-[0.92em]"
          >
            {p}
          </code>
        ) : (
          <Bold key={i} text={p} />
        )
      )}
    </>
  )
}
