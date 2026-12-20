// The Rattle crate `kc` is proved (rattle-prove --prove-only, with core from the cache) before it is
// compiled; a failed proof fails the build. Only the fault injection sets FFIC1_PROVE=0, to see what
// the differential tests notice by themselves when the proof has already refused a planted fault.
fn main() {
    println!("cargo:rerun-if-env-changed=FFIC1_PROVE");
    let prove = std::env::var("FFIC1_PROVE").map_or(true, |v| v != "0");
    rattle_build::Config::new().crate_("kc", "../rattle/kc/src/lib.rt").prove(prove).jobs(2).compile();
}
