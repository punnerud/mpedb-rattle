//! FFIC1's combined program: mpedb's Rust encoder (called from Rattle) and the proved Rattle decoder
//! (called from Rust) in one executable, checked against mpedb's original Rust.
//!
//!     ffic1-prog [--quick]
//!
//! Every check counts mismatches and prints them; the exit status is the number of failed checks.

include!(concat!(env!("OUT_DIR"), "/rattle_bindings.rs"));

#[path = "../../rust/shim.rs"]
mod shim;
#[path = "../../rust/spec.rs"]
mod spec;
#[path = "../../rust/layout_check.rs"]
mod layout_check;

use mpedb_types::keycode::{decode_value, encode_value};
use mpedb_types::{ColumnType, Value};
use shim::{part_of, ty_of, value_of, Decoded, KeyPart};
use std::cmp::Ordering;
use std::time::Instant;

/// The Rattle exports as Rust declares them at the crossing: with the shim's structs, which the
/// layout lens is about (ffic1/gen/layout.py reads them). rattle-build's generated `kc::ffi` has the
/// same symbols with its own copies of the structs.
mod rattle {
    use super::{Decoded, KeyPart};
    #[allow(clashing_extern_declarations)]
    extern "C" {
        pub fn kc_decode(key: *const u8, key_len: usize, ty: u32) -> Decoded;
        pub fn kc_roundtrip(part: KeyPart, ty: u32) -> Decoded;
    }
}

fn rattle_decode(key: &[u8], ty: u32) -> Decoded {
    unsafe { rattle::kc_decode(key.as_ptr(), key.len(), ty) }
}

const TYPES: [ColumnType; 5] =
    [ColumnType::Int64, ColumnType::Timestamp, ColumnType::Date, ColumnType::Time, ColumnType::Bool];

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
}

fn edges() -> Vec<i64> {
    let mut v = vec![i64::MIN, i64::MIN + 1, -2, -1, 0, 1, 2, i64::MAX - 1, i64::MAX];
    for s in 0..63 {
        let p = 1i64 << s;
        v.extend([p - 1, p, p + 1, -p, -p - 1, -p + 1]);
    }
    v.sort();
    v.dedup();
    v
}

fn parts(rng: &mut Rng, random: usize) -> Vec<KeyPart> {
    let mut out = vec![KeyPart { kind: 0, word: 0 }, KeyPart { kind: 5, word: 0 }, KeyPart { kind: 5, word: 1 }];
    for kind in 1..=4 {
        for x in edges() {
            out.push(KeyPart { kind, word: x as u64 });
        }
        for _ in 0..random {
            out.push(KeyPart { kind, word: rng.next() });
        }
    }
    out
}

struct Check {
    name: &'static str,
    cases: u64,
    bad: u64,
    start: Instant,
}

impl Check {
    fn new(name: &'static str) -> Check {
        Check { name, cases: 0, bad: 0, start: Instant::now() }
    }
    fn case(&mut self, ok: bool, what: impl FnOnce() -> String) {
        self.cases += 1;
        if !ok {
            self.bad += 1;
            if self.bad <= 5 {
                println!("  MISMATCH {}: {}", self.name, what());
            }
        }
    }
    fn done(self) -> bool {
        let verdict = if self.bad == 0 { "PASS" } else { "FAIL" };
        println!(
            "{verdict}  {:<34} {:>12} cases, {:>8} mismatches, {:7.2} s",
            self.name,
            self.cases,
            self.bad,
            self.start.elapsed().as_secs_f64()
        );
        self.bad == 0
    }
}

fn mpedb_dec(key: &[u8], ty: ColumnType) -> Option<(Value, usize)> {
    let mut pos = 0;
    decode_value(key, &mut pos, ty).ok().map(|v| (v, pos))
}

fn ours_dec(key: &[u8], ty: ColumnType) -> Option<(Value, usize)> {
    let mut pos = 0;
    shim::decode_value_via(rattle_decode, key, &mut pos, ty).map(|v| (v, pos))
}

/// B, exhaustive: every key of 0 to 3 bytes, at every column type.
fn decode_exhaustive(quick: bool) -> bool {
    let (max, name) =
        if quick { (2, "B decode, every key of <= 2 bytes") } else { (3, "B decode, every key of <= 3 bytes") };
    let mut c = Check::new(name);
    let mut key = [0u8; 3];
    for len in 0..=max {
        for n in 0..(1u32 << (8 * len)) {
            for (i, k) in key.iter_mut().enumerate().take(len) {
                *k = (n >> (8 * i)) as u8;
            }
            for ty in TYPES {
                let (a, b) = (ours_dec(&key[..len], ty), mpedb_dec(&key[..len], ty));
                c.case(a == b, || format!("{:?} {ty:?}: rattle {a:?}, mpedb {b:?}", &key[..len]));
            }
        }
    }
    c.done()
}

/// B, sampled: long keys with every tag byte, edge and random tails. 9 bytes is a whole i64 key, 8 is one
/// cut short by a byte, and 10 has a byte after it.
fn decode_long(rng: &mut Rng, quick: bool) -> bool {
    let mut c = Check::new("B decode, 8-, 9- and 10-byte keys");
    let random = if quick { 2_000 } else { 200_000 };
    let mut tails: Vec<u64> = edges().iter().map(|&x| (x as u64) ^ (1 << 63)).collect();
    tails.extend((0..random).map(|_| rng.next()));
    for tag in 0..=255u8 {
        for &t in &tails {
            if tag > 2 && (t & 0xff) > 3 {
                continue; // other tags are refused at byte 0: sample them lightly
            }
            let mut key = [0u8; 10];
            key[0] = tag;
            key[1..9].copy_from_slice(&t.to_be_bytes());
            key[9] = (t >> 7) as u8;
            for len in [2, 8, 9, 10] {
                for ty in TYPES {
                    let (a, b) = (ours_dec(&key[..len], ty), mpedb_dec(&key[..len], ty));
                    c.case(a == b, || format!("{:?} {ty:?}: rattle {a:?}, mpedb {b:?}", &key[..len]));
                }
            }
        }
    }
    c.done()
}

/// C: Rattle calls mpedb's encoder through the import and decodes in Rattle.
fn roundtrip(rng: &mut Rng, quick: bool) -> bool {
    let mut c = Check::new("C round trip through Rust and Rattle");
    for p in parts(rng, if quick { 2_000 } else { 250_000 }) {
        let v = value_of(p).unwrap();
        let mut key = Vec::new();
        encode_value(&mut key, &v);
        for ty in TYPES {
            if p.kind != 0 && Some(p.kind) != ty_of(ty) {
                continue;
            }
            let t = ty_of(ty).unwrap();
            let d = unsafe { rattle::kc_roundtrip(p, t) };
            c.case(d.len == key.len() && d.part == p, || format!("{p:?} at {t}: got {d:?}"));
            // and the same key, decoded by Rattle when Rust calls it (B), is mpedb's value
            let back = ours_dec(&key, ty);
            c.case(back == Some((v.clone(), key.len())), || format!("{v:?}: {back:?}"));
        }
    }
    c.done()
}

/// A, from Rust's side: the bytes mpedb's encoder gives the import are the contract's `specs.enc`
/// (the Rust mirror), so the axiom Rattle took is true at these inputs.
fn encode_matches_spec(rng: &mut Rng, quick: bool) -> bool {
    let mut c = Check::new("A encode = specs.enc (mirror)");
    for p in parts(rng, if quick { 2_000 } else { 250_000 }) {
        let mut out = [0xa5u8; 16];
        let n = unsafe { shim::mpedb_kc_encode(p, out.as_mut_ptr(), out.len()) };
        let want = spec::enc(p.kind as u128, p.word as u128);
        c.case(out[..n] == want[..], || format!("{p:?}: {:?} vs {want:?}", &out[..n]));
    }
    c.done()
}

/// mpedb's order property on the same values (also proved by Kani; here as a test of the build).
fn order(rng: &mut Rng, quick: bool) -> bool {
    let mut c = Check::new("order: memcmp(keys) = SQL order");
    let ps = parts(rng, if quick { 200 } else { 2_000 });
    for (i, &a) in ps.iter().enumerate() {
        for &b in ps.iter().skip(i % 7).step_by(7) {
            if a.kind != 0 && b.kind != 0 && a.kind != b.kind {
                continue;
            }
            let (va, vb) = (value_of(a).unwrap(), value_of(b).unwrap());
            let (mut ka, mut kb) = (Vec::new(), Vec::new());
            encode_value(&mut ka, &va);
            encode_value(&mut kb, &vb);
            let want = match (&va, &vb) {
                (Value::Null, Value::Null) => Ordering::Equal,
                (Value::Null, _) => Ordering::Less,
                (_, Value::Null) => Ordering::Greater,
                _ => va.sql_cmp(&vb).unwrap().unwrap(),
            };
            c.case(ka.cmp(&kb) == want, || format!("{va:?} {vb:?}"));
        }
    }
    c.done()
}

fn main() {
    let quick = std::env::args().any(|a| a == "--quick");
    // the generated wrapper starts the Rattle runtime once; after that the raw calls are allowed
    // (without the proof, as in the fault injection, rattle-build makes the wrapper an unsafe fn)
    #[allow(unused_unsafe)]
    let _ = unsafe { kc::kc_decode(&[0], 1) };
    assert!(part_of(&Value::Int(-1)).is_some());
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let started = Instant::now();
    let results = [
        decode_exhaustive(quick),
        decode_long(&mut rng, quick),
        roundtrip(&mut rng, quick),
        encode_matches_spec(&mut rng, quick),
        order(&mut rng, quick),
    ];
    let failed = results.iter().filter(|ok| !**ok).count();
    println!("ffic1-prog: {} of {} checks failed, {:.1} s", failed, results.len(), started.elapsed().as_secs_f64());
    std::process::exit(failed as i32);
}
