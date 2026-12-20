// FFIC1: print the Rust mirror's answers (ffic1/rust/spec.rs) on fixed inputs, for
// ffic1/gen/vectors.py. Built by ffic1/gen/vectors.sh with plain rustc.
#[path = "../rust/spec.rs"]
mod spec;

fn bytes(xs: &[u8]) -> String {
    xs.iter().map(|b| b.to_string()).collect::<Vec<_>>().join(" ")
}

fn main() {
    let mut words: Vec<u64> = vec![0, 1, 2, 255, 256, 1 << 31, (1 << 32) - 1, 1 << 32, (1 << 63) - 1];
    words.extend([1u64 << 63, (1u64 << 63) + 1, u64::MAX - 1, u64::MAX, 0x0123_4567_89ab_cdef]);
    for kind in 0..=5u128 {
        for &w in &words {
            let w = if kind == 0 { 0 } else if kind == 5 { (w & 1) as u128 } else { w as u128 };
            let e = spec::enc(kind, w);
            println!("enc {kind} {w} = {}", bytes(&e));
            for ty in 1..=5u128 {
                let mut key = e.to_vec();
                key.push(7);
                let d = spec::dec(ty, &key);
                println!("dec {ty} {} = {} {} {}", bytes(&key), d.len, d.kind, d.word);
            }
        }
    }
    let odd: [&[u8]; 7] = [&[], &[2], &[1], &[1, 2], &[1, 1], &[1, 0, 0, 0, 0, 0, 0, 0], &[0, 9]];
    for key in odd {
        for ty in 0..=6u128 {
            let d = spec::dec(ty, key);
            println!("dec {ty} {} = {} {} {}", bytes(key), d.len, d.kind, d.word);
        }
    }
}
