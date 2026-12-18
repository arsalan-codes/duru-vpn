#!/usr/bin/env bash
# Surface compiler diagnostics in the Actions check without publishing build logs.
set -euo pipefail
log=$(mktemp)
trap 'rm -f "$log"' EXIT
if "$@" 2>&1 | tee "$log"; then
  exit 0
else
  status=$?
fi
# Keep the compiler's status and restrict annotations to error lines.
awk '/^error(\[E[0-9]+\])?: |^ *--> .*\.rs:|^e: |^.*\.go:[0-9]+:[0-9]+: |^Execution failed for task |^> Could not |^FAILURE: |^.*\.kt:[0-9]+:|^fatal: |^Caused by: / {
    gsub(/%/, "%25")
    gsub(/\r/, "")
    print "::error::" substr($0, 1, 500)
    if (++n == 10) exit
}' "$log"
exit "$status"
