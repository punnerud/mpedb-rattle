#!/bin/bash
# Clones mpedb at the commit in MPEDB_COMMIT into upstream/. Bump MPEDB_COMMIT on purpose.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
commit=$(tr -d '[:space:]' < "$root/MPEDB_COMMIT")
if [ ! -d "$root/upstream/.git" ]; then
  git clone --filter=blob:none https://github.com/punnerud/mpedb "$root/upstream"
fi
git -C "$root/upstream" fetch --quiet origin
git -C "$root/upstream" -c advice.detachedHead=false checkout --quiet "$commit"
echo "upstream/ at $(git -C "$root/upstream" rev-parse --short HEAD)"
