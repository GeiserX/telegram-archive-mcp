#!/usr/bin/env bash
# Usage: release-notes.sh <version>
#
# Prints the CHANGELOG.md entry of a version, and fails when there is none.
set -euo pipefail

notes=$(awk -v heading="## [$1]" '
  index($0, heading) == 1 { found = 1; next }
  found && (/^## / || /^\[[^]]+\]: /) { exit }
  found { print }
' "$(dirname "$0")/../../CHANGELOG.md" | sed '/./,$!d')
if [ -z "$notes" ]; then
  echo "::error file=CHANGELOG.md::no entry for $1" >&2
  exit 1
fi
printf '%s\n' "$notes"
