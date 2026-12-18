/** `value` (a URL search parameter, say) when it is one of `allowed`, else `fallback`. */
export function oneOf<T extends string>(
  value: string | null,
  allowed: readonly T[],
  fallback: T
): T {
  return allowed.find((a) => a === value) ?? fallback
}
