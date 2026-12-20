#!/bin/bash
# Applies the RFIX1 patches to a checkout of mpedb at MPEDB_COMMIT (default: upstream/, from
# tools/fetch-mpedb.sh), in the order of `series`, as working-tree changes (no commits).
#
#   patches/apply.sh                      all of `series`, into upstream/
#   patches/apply.sh --check              only check that they apply, change nothing
#   patches/apply.sh [--check] [--dir D] [0003-...patch ...]   a subset (in the order given) or another checkout
#   patches/apply.sh --am [--dir D]       commit them instead, one commit per patch (git am)
#
# Refuses a checkout that is not at MPEDB_COMMIT or has local changes, so the patches always land
# on the tree they were made against. Every patch but 0007 (it needs 0006)
# also applies on its own to MPEDB_COMMIT.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
commit=$(tr -d '[:space:]' < "$root/MPEDB_COMMIT")
dir=$root/upstream check=0 am=0 list=()
while [ $# -gt 0 ]; do
  case $1 in
    --check) check=1 ;;
    --am) am=1 ;;
    --dir) dir=$2; shift ;;
    -h|--help) sed -n '2,12p' "$0"; exit 0 ;;
    *) list+=("$1") ;;
  esac
  shift
done
[ ${#list[@]} -gt 0 ] || while read -r p; do
  case $p in ''|'#'*) ;; *) list+=("$p") ;; esac
done < "$here/series"
[ -d "$dir/.git" ] || [ -f "$dir/.git" ] || { echo "apply.sh: $dir is not a git checkout (run tools/fetch-mpedb.sh)" >&2; exit 1; }
head=$(git -C "$dir" rev-parse HEAD)
[ "$head" = "$commit" ] || { echo "apply.sh: $dir is at ${head:0:12}, the patches are against ${commit:0:12}" >&2; exit 1; }
[ -z "$(git -C "$dir" status --porcelain --untracked-files=no)" ] || { echo "apply.sh: $dir has local changes" >&2; exit 1; }
paths=()
for p in "${list[@]}"; do paths+=("$here/$(basename "$p")"); done
# Check them as one sequence, each against the result of the ones before (0007 needs 0006). `git apply
# --check` alone would try each against the original tree. A scratch index: the checkout is not touched.
tmp=$(mktemp -d) && trap 'rm -rf "$tmp"' EXIT
GIT_INDEX_FILE=$tmp/index git -C "$dir" read-tree HEAD
for p in "${paths[@]}"; do GIT_INDEX_FILE=$tmp/index git -C "$dir" apply --cached "$p"; done
if [ $check = 1 ]; then
  echo "apply.sh: ${#paths[@]} patch(es) apply cleanly to $dir"
elif [ $am = 1 ]; then
  git -C "$dir" am --quiet "${paths[@]}"
  git -C "$dir" log --oneline "$commit..HEAD"
else
  git -C "$dir" apply "${paths[@]}"
  git -C "$dir" diff --stat
fi
