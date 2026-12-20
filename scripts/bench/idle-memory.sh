#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# K-8.4: idle memory of the real Kipple app on macOS and Linux (Windows: idle-memory.ps1).
# Starts the release binary in portable mode (a `portable` marker next to it, so its data goes
# to a fresh `KippleData` folder there and the user's own Kipple data is never touched), waits
# for it to start, lets it idle with its window open on the first screen, and sums the memory
# of the whole process family, as spike S8 did: the app plus its webview processes (WebKit XPC
# services on macOS, WebKitWebProcess/WebKitNetworkProcess children on Linux).
#
#   bash scripts/bench/idle-memory.sh target/release/kipple [out-dir]   # RUNS=3 WAIT=45 IDLE=30
# Linux needs a display: run it under `xvfb-run -a`.
#
# Writes <out-dir>/idle.txt (key=value, the median run by RSS) and <out-dir>/idle.md.
set -euo pipefail

BIN="${1:?usage: idle-memory.sh <kipple binary> [out-dir]}"
OUT="${2:-bench-out}"
RUNS="${RUNS:-3}"
WAIT="${WAIT:-45}" # seconds to start; Linux without a desktop portal stalls ~30 s (spike S8)
IDLE="${IDLE:-30}" # seconds of idle before measuring
OS="$(uname)"
DIR="$(cd "$(dirname "$BIN")" && pwd)"
mkdir -p "$OUT"
RAW="$OUT/idle-raw.tsv"
: > "$RAW"
touch "$DIR/portable"

descendants() { # pid -> pid and all its descendants
  echo "$1"
  for child in $(ps -o pid= --ppid "$1" 2>/dev/null); do descendants "$child"; done
}

webkit_pids() { # macOS: WebKit service processes (launchd's children, not ours)
  ps -axo pid=,comm= | awk '/com\.apple\.WebKit\./ {print $1}'
}

measure() { # pid -> "processes rss_kib private_kib"
  local pid=$1 pids rss=0 priv=0 n=0 fp
  if [ "$OS" = Darwin ]; then
    pids="$pid $(comm -13 <(sort <<<"$WEBKIT_BEFORE") <(webkit_pids | sort))"
  else
    pids="$(descendants "$pid")"
  fi
  for p in $pids; do
    kill -0 "$p" 2>/dev/null || continue
    n=$((n + 1))
    rss=$((rss + $(ps -o rss= -p "$p" | tr -d ' ')))
    if [ "$OS" = Darwin ]; then
      # Physical footprint (Activity Monitor's number). Apple's WebKit services need sudo
      # (passwordless on CI); without it they count by RSS only.
      fp=$({ vmmap -summary "$p" 2>/dev/null || sudo -n vmmap -summary "$p" 2>/dev/null || true; } |
        awk '/^Physical footprint:/ {print $3; exit}')
      case "$fp" in
        *K) priv=$((priv + ${fp%K})) ;;
        *M) priv=$((priv + $(awk "BEGIN {printf \"%d\", ${fp%M} * 1024}"))) ;;
        *G) priv=$((priv + $(awk "BEGIN {printf \"%d\", ${fp%G} * 1048576}"))) ;;
      esac
    else
      # PSS: shared pages split fairly between the processes that use them.
      priv=$((priv + $(awk '/^Pss:/ {print $2}' "/proc/$p/smaps_rollup" 2>/dev/null || echo 0)))
    fi
  done
  echo "$n $rss $priv"
}

stop_tree() { # the app and everything it started; leftovers break the next run on Linux
  local pids
  if [ "$OS" = Darwin ]; then pids="$1"; else pids="$(descendants "$1")"; fi
  kill $pids 2>/dev/null || true
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    kill -0 $pids 2>/dev/null || return 0
    sleep 0.5
  done
  kill -9 $pids 2>/dev/null || true
}

pid=""
trap '[ -n "$pid" ] && stop_tree "$pid"; rm -f "$DIR/portable"' EXIT

for run in $(seq "$RUNS"); do
  rm -rf "$DIR/KippleData" # a first launch every time
  WEBKIT_BEFORE="$([ "$OS" = Darwin ] && webkit_pids || true)"
  "$BIN" >"$OUT/idle-$run.log" 2>&1 &
  pid=$!
  sleep $((WAIT + IDLE))
  if ! kill -0 "$pid" 2>/dev/null; then
    echo "run $run: the app exited early (see $OUT/idle-$run.log)" >&2
    exit 1
  fi
  read -r n rss priv < <(measure "$pid")
  printf '%s\t%s\t%s\t%s\n' "$run" "$n" "$rss" "$priv" | tee -a "$RAW"
  stop_tree "$pid"
  wait "$pid" 2>/dev/null || true
  pid=""
  sleep 2
done
rm -rf "$DIR/KippleData"

second=$([ "$OS" = Darwin ] && echo "physical footprint" || echo "PSS")
sort -t$'\t' -k3 -n "$RAW" | awk -F'\t' -v n="$RUNS" -v out="$OUT" -v os="$OS" -v second="$second" \
  -v wait="$WAIT" -v idle="$IDLE" '
  NR == int((n + 1) / 2) {
    printf "idle_processes=%d\nidle_rss_mb=%d\nidle_private_mb=%d\n", $2, $3 / 1024, $4 / 1024 > (out "/idle.txt")
    printf "### Idle memory · %s · window open, first launch (median of %d, %ds start + %ds idle)\n\n", os, n, wait, idle > (out "/idle.md")
    printf "| Processes | RSS (MiB) | %s (MiB) |\n|---|---|---|\n| %d | %d | %d |\n", second, $2, $3 / 1024, $4 / 1024 > (out "/idle.md")
  }'
cat "$OUT/idle.txt" "$OUT/idle.md"
