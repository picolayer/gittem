/** A file on the Code page, optionally at a line. */
export function fileHref(path: string, line?: number) {
  return `/code?tab=files&file=${encodeURIComponent(path)}${line ? `&line=${line}` : ""}`
}
