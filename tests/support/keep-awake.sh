#!/bin/sh
set -e
# Both tests treat the file's presence as readiness. Publish only a complete line.
here=${0%/*}
printf '%s\n' "$$ $*" > "$here/awake.tmp"
mv "$here/awake.tmp" "$here/awake"
exec sleep 60
