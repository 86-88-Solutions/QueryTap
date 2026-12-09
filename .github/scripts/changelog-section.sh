#!/usr/bin/env bash
# Prints the CHANGELOG.md section for one version, without its heading.
# Usage: changelog-section.sh <version> [changelog-file]
# Exits with an error if the section is missing or empty.
set -euo pipefail

version="${1:?usage: changelog-section.sh <version> [changelog-file]}"
file="${2:-CHANGELOG.md}"

section=$(awk -v v="$version" '
  /^## \[/ {
    if (found) exit
    if (index($0, "## [" v "]") == 1) { found = 1; next }
  }
  found && /^\[[^]]+\]: / { exit }
  found { print }
' "$file" | sed -e '/./,$!d' | sed -e :a -e '/^\n*$/{$d;N;ba' -e '}')

if [ -z "${section//[[:space:]]/}" ]; then
  echo "No entries for version $version in $file. Add a '## [$version] - YYYY-MM-DD' section first." >&2
  exit 1
fi

printf '%s\n' "$section"
