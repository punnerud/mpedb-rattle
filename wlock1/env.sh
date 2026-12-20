# WLOCK1 build/test env: RFIX1's (rustup stable for clippy + tests, scratch under mpedb-rattle/scratch),
# with WLOCK1's own test dir.
source /Volumes/StorSSD/mpedb-rattle/rfix1/env.sh
export MPEDB_TEST_DIR=$S/wlock1/testdir
mkdir -p "$MPEDB_TEST_DIR"
