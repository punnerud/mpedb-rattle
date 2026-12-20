# Sourced by every BENCH0 script: toolchain, Rattle and scratch locations. Night rules: nice 10, -j 2.
B0_ROOT=${MPEDB_RATTLE_ROOT:-/Volumes/StorSSD/mpedb-rattle}
S=$B0_ROOT/scratch
export TMPDIR=$S/tmp
if [ -n "${MPEDB_RATTLE_CI:-}" ]; then        # CI (wlock2-bench workflow): the runner's own toolchain
  export CARGO=$(command -v cargo)
else
  export RUSTC=/opt/homebrew/bin/rustc RUSTC_WRAPPER= CARGO_BUILD_RUSTC_WRAPPER=
  # Homebrew's cargo doesn't start on this Mac (libllhttp); rustup's does.
  export CARGO=$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin/cargo
fi
export CARGO_BUILD_JOBS=${JOBS:-2}
export CARGO_TARGET_DIR=$S/target
export RATTLE_BIN=$S/bin/rattle            # copy of rattle/scratch/m4-2/stage2/rattle (sha256 5da56f7c...)
export RATTLE_SRC=/Volumes/StorSSD/rattle/rattle
export RATTLE_STORE=$S/rattle-store         # cp -Rc of CARGO1's store (same rattle sha256)
mkdir -p "$TMPDIR"
