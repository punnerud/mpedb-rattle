# RFIX1 build/test env: rustup stable (1.96) for clippy+tests, scratch under mpedb-rattle/scratch.
R=${MPEDB_RATTLE_ROOT:-/Volumes/StorSSD/mpedb-rattle}   # MPEDB_RATTLE_ROOT: elsewhere, e.g. in CI
S=$R/scratch
export TMPDIR=$S/tmp
[ -n "${MPEDB_RATTLE_CI:-}" ] || export PATH=$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH
unset RUSTC RUSTC_WRAPPER CARGO_BUILD_RUSTC_WRAPPER
export CARGO_BUILD_JOBS=2
export MPEDB_TEST_DIR=$S/rfix1/testdir
mkdir -p "$TMPDIR" "$MPEDB_TEST_DIR"
