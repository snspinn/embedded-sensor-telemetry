#!/usr/bin/env bash
set -euo pipefail

DATABASE_URL=${1:?usage: $0 DATABASE_URL [DURATION_S] [RATE]}
DURATION=${2:-30}
RATE=${3:-5000}
GEN=/tmp/ttyGEN
ING=/tmp/ttyING
OUT=bench-results/$(date +%Y%m%d-%H%M%S)

if (( $(cat /proc/sys/kernel/perf_event_paranoid) > 1 )); then
    echo "perf is blocked for non-root users. Run: sudo sysctl kernel.perf_event_paranoid=1" >&2
    exit 1
fi

CARGO_PROFILE_RELEASE_DEBUG=true cargo build --release -p ingestor -p framegen
mkdir -p "$OUT"

socat pty,raw,echo=0,link=$GEN pty,raw,echo=0,link=$ING &
SOCAT=$!
trap 'kill $SOCAT 2>/dev/null || true' EXIT
while [[ ! -e $GEN || ! -e $ING ]]; do sleep 0.1; done

DATABASE_URL=$DATABASE_URL flamegraph -o "$OUT/ingestor.svg" -- \
    target/release/ingestor --port $ING --listen 127.0.0.1:0 > /dev/null 2> "$OUT/ingestor.log" &
FLAMEGRAPH=$!
sleep 2
# framegen blocks forever on a full pty if nothing reads the other end.
kill -0 $FLAMEGRAPH 2>/dev/null || { echo "ingestor/flamegraph exited early:" >&2; cat "$OUT/ingestor.log" >&2; exit 1; }

target/release/framegen --port $GEN --rate "$RATE" --duration "$DURATION" 2>&1 | tee "$OUT/framegen.log" >&2
# Background jobs in a script ignore SIGINT. Anchored to skip perf's own command line and a service-run ingestor.
pkill -TERM -f "^target/release/ingestor --port $ING"
wait $FLAMEGRAPH

{
    echo "rate=$RATE/s duration=${DURATION}s"
    grep '^Sent' "$OUT/framegen.log"
    echo "stored:          $(psql "$DATABASE_URL" -XAtc 'SELECT count(*) FROM telemetry_frames')"
    echo "pipeline drops:  $(grep -c 'Pipeline full' "$OUT/ingestor.log")"
    echo "decode errors:   $(grep -c 'Dropping frame' "$OUT/ingestor.log")"
    echo "seq gap events:  $(grep -c 'Sequence gap' "$OUT/ingestor.log")"
} | tee "$OUT/summary.txt"
echo "Results in $OUT"
