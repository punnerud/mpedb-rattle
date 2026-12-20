fn main() {
    rattle_build::Config::new()
        .crate_("k", "rattle/k/src/lib.rt")
        .unproved()
        .jobs(2)
        .compile();
}
