#!/bin/bash
# Daily trim of target/debug (Bryan's crontab, 5:15). It reached 108 GB and filled the disk (2027-01-01).
# Only target/debug: previous-app, macos-package and release sit beside it in target/ and must survive.
# Skips while a PhotoCraft build runs; deletes files no build has read in 3 days. Cargo rebuilds what it needs.
set -u
T="$(cd "$(dirname "$0")/.." && pwd)/target/debug"
[ -d "$T" ] || exit 0
/usr/sbin/lsof "$T/.cargo-lock" "$T/.cargo-build-lock" 2>/dev/null | grep -q . && exit 0
find "$T/incremental" -mindepth 2 -maxdepth 2 -type d -name 's-*' -mtime +3 -prune -exec rm -rf {} + 2>/dev/null
find "$T" -type f -atime +3 -delete
find "$T" -mindepth 1 -type d -empty -delete
