#!/usr/bin/env bash
# Run a command; if it fails, publish the important lines of its output as a
# GitHub Actions error annotation. Annotations are readable without signing
# in, unlike raw job logs, which makes CI failures easy to inspect remotely.
#
# Usage: annotate-on-failure.sh "<title>" <command> [args...]
set -uo pipefail

title=$1
shift
log=$(mktemp)

"$@" 2>&1 | tee "$log"
status=${PIPESTATUS[0]}

if [ "$status" -ne 0 ]; then
  # Strip ANSI colours, keep lines that look like errors (plus the line after
  # each, which usually holds the location), cap the size, and encode
  # newlines the way workflow commands require.
  summary=$(perl -ne '
      s/\e\[[0-9;]*[A-Za-z]//g;
      if ($keep) { print; $keep = 0; next }
      if (/error|Error|ERROR|undefined reference|cannot find|not found|No such file|Could NOT find|failed|panicked/) { print; $keep = 1 }
    ' "$log" | tail -n 60 | perl -pe 's/%/%25/g; s/\r//g; s/\n/%0A/g')
  if [ -z "$summary" ]; then
    summary=$(tail -n 40 "$log" | perl -pe 's/\e\[[0-9;]*[A-Za-z]//g; s/%/%25/g; s/\r//g; s/\n/%0A/g')
  fi
  echo "::error title=${title}::${summary}"
fi
exit "$status"
