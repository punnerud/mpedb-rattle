#!/bin/bash
# FFIC1: install Kani for the current user, everything under scratch/tools (ignored by git), and
# write scratch/tools/env.sh, which ffic1/kani/run.sh and ffic1/faults/faults.py source.
# Native arm64 only: Kani 0.68.0 publishes an aarch64-apple-darwin bundle (CBMC and its own nightly
# rustc). Nothing goes to ~/.cargo, ~/.rustup or the system.
#
# What it installs (sizes on 2026-12-20):
#   scratch/tools/cargo    kani-verifier 0.68.0 (cargo-kani, kani) and a rustup binary   49 MB
#   scratch/tools/kani     the Kani 0.68.0 release bundle (kani-driver, CBMC, ...)       352 MB
#   scratch/tools/rustup   the toolchain nightly-2026-08-21-aarch64-apple-darwin         1.3 GB
set -euo pipefail
T=/Volumes/StorSSD/mpedb-rattle/scratch/tools
mkdir -p "$T" /Volumes/StorSSD/mpedb-rattle/scratch/tmp
cat > "$T/env.sh" <<EOF
# FFIC1 tool locations (all on StorSSD). Source before running Kani.
T=$T
export CARGO_HOME=\$T/cargo
export RUSTUP_HOME=\$T/rustup
export KANI_HOME=\$T/kani
export TMPDIR=/Volumes/StorSSD/mpedb-rattle/scratch/tmp
export PATH=\$CARGO_HOME/bin:\$HOME/.cargo/bin:\$PATH
export CARGO_BUILD_JOBS=2
EOF
. "$T/env.sh"
# The user's stable rustc builds the installer (rustup can't pick one with an empty RUSTUP_HOME).
RUSTC=$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin/rustc \
  nice -n 10 "$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin/cargo" install --locked -j 2 kani-verifier --version 0.68.0
# `cargo kani setup` wants rustup in CARGO_HOME; it self-updates that copy only.
mkdir -p "$CARGO_HOME/bin"
[ -e "$CARGO_HOME/bin/rustup" ] || cp "$HOME/.cargo/bin/rustup" "$CARGO_HOME/bin/rustup"
nice -n 10 cargo-kani setup
