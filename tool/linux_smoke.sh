#!/usr/bin/env bash
# Opens MPaint Studio on Linux under a virtual screen, lets it draw a test
# stroke and checks its report against the startup budget. Used by the
# Mobile builds workflow. Needs xvfb-run.
#   tool/linux_smoke.sh path/to/mpaint_studio [startup budget in ms]
set -euo pipefail
app="$1"
budget="${2:-10000}"
report="$(mktemp -d)/smoke.txt"
home="$(mktemp -d)"
export MPAINT_SMOKE_FILE="$report" HOME="$home" XDG_DATA_HOME="$home/data" XDG_CONFIG_HOME="$home/config"
timeout 120 xvfb-run -a -s "-screen 0 1600x1000x24" "$app" >/dev/null 2>&1 || true
if [ ! -f "$report" ]; then
  echo "MPaint Studio did not report that it drew"
  exit 1
fi
line="$(cat "$report")"
echo "MPaint Studio: $line"
case "$line" in ok*) ;; *) exit 1 ;; esac
startup="$(sed -n 's/.*startup_ms=\([0-9]*\).*/\1/p' <<<"$line")"
echo "startup ${startup} ms (budget ${budget} ms)"
[ -n "$startup" ] && [ "$startup" -le "$budget" ]
