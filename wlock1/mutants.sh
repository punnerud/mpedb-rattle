#!/bin/bash
# WLOCK1: run 0006's new tests against deliberately broken versions of 0006. Each mutant is one
# textual change to the wlock1 tree, in a throwaway worktree; the named tests must FAIL.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
source "$here/env.sh"
export CARGO_TARGET_DIR=$S/wlock1/target-mutant
W=$S/wlock1/work
wt=$S/wlock1/wt/mutant
log=$S/wlock1/logs/mutants.log
: > "$log"
git -C "$W" worktree remove --force "$wt" 2>/dev/null || true
git -C "$W" worktree add -q --detach "$wt" wlock1
cd "$wt/crates/mpedb-core"
mutant() { # name file python-old python-new test-args...
  local name=$1 file=$2 old=$3 new=$4; shift 4
  git -C "$wt" checkout -q -- .
  python3 -I -c 'import sys; p,o,n=sys.argv[1:4]; s=open(p).read(); assert s.count(o)==1, "pattern"; open(p,"w").write(s.replace(o,n))' "$file" "$old" "$new" \
    || { echo "$name: PATTERN NOT FOUND"; return; }
  echo "=== $name: $*" >> "$log"
  nice -n 10 cargo test -j ${J:-2} -p mpedb-core "$@" >> "$log" 2>&1
  local rc=$?
  if [ $rc -ne 0 ]; then echo "killed  $name (tests failed, rc=$rc)"; else echo "SURVIVED $name"; fi
}
mutant exec-ignored src/os.rs 'Some(v) => u64::from(v) & IDV_MASK != idv_of(w),' 'Some(_) => false,' \
  --lib -- word_lock::tests::an_exec_d_owner_is_gone
mutant exec-ignored-mp src/os.rs 'Some(v) => u64::from(v) & IDV_MASK != idv_of(w),' 'Some(_) => false,' \
  --test wlock_kill -- a_writer_that_execs_holding_the_lock_releases_it
mutant zombie-alive src/os.rs 'ProcState::Gone | ProcState::Zombie => true,' 'ProcState::Gone => true, ProcState::Zombie => false,' \
  --lib -- word_lock::tests::owner_dead_only_when_definite
mutant release-clobbers src/os.rs '                Err(_) => return,' '                Err(_) => { word.store(0, Ordering::Release); return; }' \
  --lib -- word_lock::tests::release_leaves_another_owners_word_alone
mutant live-is-dead src/os.rs 'ProcState::Live(start_us) => {
                if (start_us / 1000) & START_MASK != start_ms_of(w) {' 'ProcState::Live(start_us) => {
                if (start_us / 1000) & START_MASK == start_ms_of(w) {' \
  --lib -- wlock1::a_live_owner_is_never_taken_over
mutant no-shared-flock src/os.rs 'let me = match (self.hold_shared(true), super::word_lock::my_id()) {' 'let me = match (Ok::<bool, Error>(true), super::word_lock::my_id()) {' \
  --lib -- wlock1::a_new_file_uses_the_word_and_holds_no_flock_per_transaction
mutant registry-by-sidecar src/os.rs '            #[cfg(target_os = "macos")]
            let fd = db.as_raw_fd();' '' \
  --lib -- wlock1::a_second_path_to_the_same_file_shares_the_local_level
mutant proto-ignored src/shm/open.rs '            self.wlock_word = !self.is_private' '            self.wlock_word = false && !self.is_private' \
  --lib -- wlock1::a_new_file_uses_the_word_and_holds_no_flock_per_transaction
mutant never-dead src/os.rs '    pub fn owner_dead(w: u64) -> bool {
        let pid = pid_of(w);' '    pub fn owner_dead(w: u64) -> bool {
        if pid_of(w) != 0 { return false; }
        let pid = pid_of(w);' \
  --test wlock_kill -- writers_killed_while_holding_the_lock_lose_and_duplicate_nothing
git -C "$wt" checkout -q -- .
git -C "$W" worktree remove --force "$wt"
