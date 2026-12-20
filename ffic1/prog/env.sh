# Sourced by ffic1/prog's scripts: toolchain, the native rattle, its store and the proof cache.
. /Volumes/StorSSD/mpedb-rattle/ffic1/env.sh
export RUSTC=/opt/homebrew/bin/rustc RUSTC_WRAPPER= CARGO_BUILD_RUSTC_WRAPPER=
export CARGO=$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin/cargo
export CARGO_BUILD_JOBS=2 NUM_JOBS=2
export CARGO_TARGET_DIR=$S/target-prog
export RATTLE_BIN=$RATTLE RATTLE_SRC=$RATTLE_SOURCE RATTLE_PROVE_SOURCE=$RATTLE_SOURCE
export RATTLE_STORE=$S/rattle-store/store-5b3a72f703b4   # cp -Rc of rel2/guide's store (same rattle)
export RATTLE_PROVE_THREADS=2
