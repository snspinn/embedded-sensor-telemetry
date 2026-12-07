#!/usr/bin/env bash

DATABASE_URL=$1

echo "setting up tmp TTY"
socat pty,raw,echo=0,link=/tmp/ttyGEN pty,raw,echo=0,link=/tmp/ttyING
echo "running framegen"
target/release/framegen --port /tmp/ttyGEN --rate 5000
echo "cargo flamegraph"
DATABASE_URL={{.BENCH_DATABASE}} cargo flamegraph -p ingestor --bin ingestor -o ingestor.svg -- --port /tmp/ttyING
echo "sleeping.."
sleep 30

echo "Done. Exiting."
exit 0