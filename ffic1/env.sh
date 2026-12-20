# FFIC1 environment: the native rattle (REL2's release candidate), the fork's sources, and a clone of
# REL2's proof cache (logic + core), keyed as the original so that core is "proved already".
F=/Volumes/StorSSD/mpedb-rattle/ffic1
S=/Volumes/StorSSD/mpedb-rattle/scratch/ffic1
export TMPDIR=/Volumes/StorSSD/mpedb-rattle/scratch/tmp
export RATTLE=/Volumes/StorSSD/rattle/scratch/rel2/rc3/dist/rattle-aarch64-macos   # sha256 5b3a72f7...
export RATTLE_SOURCE=/Volumes/StorSSD/rattle/rattle                                  # library/ = f2418174f's
export RATTLE_PROVE_CACHE=$S/pcache                                                  # cp -Rc of rel2/pcache
export RATTLE_PROVE_KEY_CACHE=/Volumes/StorSSD/rattle/scratch/rel2/pcache
export RATTLE_PROVE_KEY_SOURCE=/Volumes/StorSSD/rattle/scratch/rel2/wt/rattle
PROVE=$RATTLE_SOURCE/tools/prove/rattle-prove
mkdir -p "$TMPDIR" "$S"
