#!/bin/sh
# Print the CHANGELOG.md section of one version, without its heading: the release notes.
#   scripts/release/notes.sh 0.2.0 [CHANGELOG.md]
set -eu
version=${1#v}
file=${2:-CHANGELOG.md}
awk -v v="$version" '
  index($0, "## [" v "]") == 1 { on = 1; next }
  on && /^## \[/ { exit }
  on && /^\[[^]]+\]: / { exit }
  on { print }
' "$file" | sed -e '/./,$!d' | awk '{ lines[NR] = $0 } END { n = NR; while (n > 0 && lines[n] == "") n--; for (i = 1; i <= n; i++) print lines[i] }'
