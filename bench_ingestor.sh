#!/usr/bin/env bash

DATABASE_URL=$1

socat pty,raw,echo=0,link=/tmp/ttyGEN pty,raw,echo=0,link=/tmp/ttyING && \
target/release/framegen --port /tmp/ttyGEN --rate 5000 && \
DATABASE_URL={{.BENCH_DATABASE}} cargo flamegraph -p ingestor --bin ingestor -o ingestor.svg -- --port /tmp/ttyING

&& sleep 30

exit 0