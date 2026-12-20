//! BENCH0: what a call into Rattle costs, and how fast three mpedb kernels run in Rattle against
//! mpedb's own Rust, on the same inputs, with the results checked equal.
//!
//! Timing: macOS's clock ticks at 24 MHz (41.7 ns), too coarse for one call, so every number is
//! taken over a BATCH of calls (`ns/op` = batch time / batch size) and p50/p99 are over the batches.
//! After each batch the core the thread is on is read (`pthread_cpu_number_np`), and the report
//! says which cores ran.
//!
//!     bench0 [all|call|keycode|btree|wal] [--quick]

include!(concat!(env!("OUT_DIR"), "/rattle_bindings.rs"));

mod rref;

use std::collections::BTreeMap;
use std::hint::black_box;
use std::time::Instant;

use mpedb_core::btree;
use mpedb_core::pagestore::test_store::TestStore;
use mpedb_core::pagestore::PageStore;
use mpedb_core::shm::{decode_wal_record, encode_wal_record, WalPageImg, WAL_PAGE_ENTRY, WAL_RECORD_FIXED};
use mpedb_types::keycode::encode_value;
use mpedb_types::{Value, PAGE_SIZE};

// ------------------------------------------------------------------ measurement

extern "C" {
    fn pthread_cpu_number_np(cpu: *mut usize) -> i32;
    fn pthread_set_qos_class_self_np(qos: u32, relpri: i32) -> i32;
}

const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;
const QOS_CLASS_BACKGROUND: u32 = 0x09;

/// Number of E cores: on Apple silicon the E cores are cpu numbers 0..n_e (checked here: a
/// background-QoS run sees only 0..5 on the M3 Pro, which has 6).
fn n_ecores() -> usize {
    let mut v: i32 = 0;
    let mut len = std::mem::size_of::<i32>();
    let name = b"hw.perflevel1.logicalcpu\0";
    let r = unsafe {
        libc::sysctlbyname(name.as_ptr() as *const libc::c_char, &mut v as *mut i32 as *mut libc::c_void, &mut len, std::ptr::null_mut(), 0)
    };
    if r == 0 { v as usize } else { 0 }
}

fn cpu_now() -> usize {
    let mut c = usize::MAX;
    unsafe { pthread_cpu_number_np(&mut c) };
    c
}

struct Cfg {
    batches: usize,
    /// seconds per measurement, at most
    budget: f64,
    /// `wal0`..`wal2`: only that WAL case
    wal_case: Option<usize>,
}

static mut CPUS: Option<BTreeMap<usize, u64>> = None;

fn note_cpu() {
    let c = cpu_now();
    // single-threaded program
    #[allow(static_mut_refs)]
    unsafe {
        *CPUS.get_or_insert_with(BTreeMap::new).entry(c).or_default() += 1;
    }
}

/// Runs `f` (which does `per` operations) `cfg.batches` times after a warm-up, prints and returns
/// (p50, p99, min) ns per operation.
/// Each measurement is capped at `cfg.budget` s (1.5, or 0.25 with --quick; night rules): slow arms get fewer batches, never
/// fewer than 50.
fn measure(cfg: &Cfg, name: &str, per: usize, mut f: impl FnMut()) -> (f64, f64, f64) {
    let t = Instant::now();
    f();
    let one = t.elapsed().as_secs_f64().max(1e-9);
    let batches = cfg.batches.min(((cfg.budget / one) as usize).max(50));
    for _ in 0..(batches / 10).max(3) {
        f();
    }
    let mut v = Vec::with_capacity(batches);
    let ne = n_ecores();
    let mut on_e = 0usize;
    for _ in 0..batches {
        let t = Instant::now();
        f();
        v.push(t.elapsed().as_nanos() as f64 / per as f64);
        note_cpu();
        if cpu_now() < ne {
            on_e += 1;
        }
    }
    let cores = if on_e == batches {
        "E".to_string()
    } else if on_e == 0 {
        "P".to_string()
    } else {
        format!("{}% E", on_e * 100 / batches)
    };
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p50 = v[v.len() / 2];
    let p99 = v[(v.len() * 99 / 100).min(v.len() - 1)];
    let min = v[0];
    println!("| {name} | {p50:.2} | {p99:.2} | {min:.2} | {batches} | {cores} |");
    (p50, p99, min)
}

fn table_head(title: &str) {
    println!();
    println!("### {title}");
    println!();
    println!("| what | p50 ns/op | p99 ns/op | min ns/op | batches | cores |");
    println!("|---|--:|--:|--:|--:|---|");
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

// ------------------------------------------------------------------ 1. call cost

#[inline(always)]
fn rust_inline_xor(a: u64, b: u64) -> u64 {
    a ^ b
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn b0_rust_noop() {
    // An empty asm statement counts as a side effect, so LLVM can't delete the call.
    unsafe { std::arch::asm!("", options(nostack, preserves_flags)) }
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn b0_rust_xor(a: u64, b: u64) -> u64 {
    unsafe { std::arch::asm!("", options(nostack, preserves_flags)) }
    a ^ b
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn b0_rust_len(p: *const u8, n: usize) -> usize {
    unsafe { std::arch::asm!("", options(nostack, preserves_flags)) }
    black_box(p);
    n
}

fn bench_call(cfg: &Cfg) {
    const PER: usize = 10_000;
    table_head("1. One call, Rust to X (batches of 10,000 calls)");
    let mut acc = 0u64;
    measure(cfg, "empty loop iteration (black_box only)", PER, || {
        for i in 0..PER as u64 {
            acc = black_box(acc.wrapping_add(i));
        }
    });
    measure(cfg, "inlined Rust xor", PER, || {
        for i in 0..PER as u64 {
            acc = black_box(rust_inline_xor(black_box(acc), i));
        }
    });
    measure(cfg, "Rust extern \"C\" no-op, #[inline(never)]", PER, || {
        for _ in 0..PER {
            b0_rust_noop();
        }
    });
    measure(cfg, "Rust extern \"C\" xor(u64,u64), #[inline(never)]", PER, || {
        for i in 0..PER as u64 {
            acc = black_box(b0_rust_xor(black_box(acc), i));
        }
    });
    let bytes = [1u8; 16];
    measure(cfg, "Rust extern \"C\" len(ptr,len), #[inline(never)]", PER, || {
        for _ in 0..PER {
            acc = acc.wrapping_add(black_box(b0_rust_len(bytes.as_ptr(), bytes.len())) as u64);
        }
    });
    // The wrapper calls rattle_runtime::init() (a Once) and then the export.
    measure(cfg, "Rattle b0_noop() via CARGO1 wrapper", PER, || {
        for _ in 0..PER {
            unsafe { k::b0_noop() };
        }
    });
    measure(cfg, "Rattle b0_noop() raw ffi (after init)", PER, || {
        for _ in 0..PER {
            unsafe { k::ffi::b0_noop() };
        }
    });
    measure(cfg, "Rattle b0_xor(u64,u64) via wrapper", PER, || {
        for i in 0..PER as u64 {
            acc = black_box(unsafe { k::b0_xor(black_box(acc), i) });
        }
    });
    measure(cfg, "Rattle b0_len(&[u8]) via wrapper", PER, || {
        for _ in 0..PER {
            acc = acc.wrapping_add(black_box(unsafe { k::b0_len(black_box(&bytes[..])) }) as u64);
        }
    });
    // First call on a new thread: Rattle makes its thread locals there.
    let t = Instant::now();
    let n = 64;
    for _ in 0..n {
        std::thread::spawn(|| unsafe { k::b0_noop() }).join().unwrap();
    }
    let with = t.elapsed().as_nanos() as f64 / n as f64;
    let t = Instant::now();
    for _ in 0..n {
        std::thread::spawn(|| b0_rust_noop()).join().unwrap();
    }
    let without = t.elapsed().as_nanos() as f64 / n as f64;
    println!(
        "| first Rattle call on a fresh thread (spawn+call+join minus spawn+join), mean of {n} | {:.0} | | | | |",
        with - without
    );
    black_box(acc);
}

// ------------------------------------------------------------------ 2a. keycode

/// The same algorithm as the Rattle kernel, in Rust over slices, so codegen is compared alone.
#[inline(never)]
fn twin_encode_int(x: i64, out: &mut [u8]) -> usize {
    if out.len() < 9 {
        return 0;
    }
    out[0] = 1;
    out[1..9].copy_from_slice(&((x as u64) ^ (1 << 63)).to_be_bytes());
    9
}

#[inline(never)]
fn twin_encode_bytes(src: &[u8], out: &mut [u8]) -> usize {
    if out.len() < 2 * src.len() + 2 {
        return 0;
    }
    out[0] = 1;
    let mut o = 1;
    for &b in src {
        out[o] = b;
        o += 1;
        if b == 0 {
            out[o] = 0xff;
            o += 1;
        }
    }
    out[o] = 0;
    o + 1
}

fn bench_keycode(cfg: &Cfg) {
    const N: usize = 4096;
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let ints: Vec<i64> = (0..N).map(|_| rng.below(1 << 40) as i64 - (1 << 39)).collect();
    // The bench's users(email) shape: "user<n>@example.com".
    let emails: Vec<String> = (0..N).map(|_| format!("user{}@example.com", rng.below(50_000))).collect();
    let int_vals: Vec<Value> = ints.iter().map(|&x| Value::Int(x)).collect();
    let text_vals: Vec<Value> = emails.iter().map(|s| Value::Text(s.clone())).collect();

    // ---- equality checks first
    let mut buf = Vec::with_capacity(64);
    let mut out = [0u8; 128];
    let mut all = vec![0u8; 9 * N];
    for (x, v) in ints.iter().zip(&int_vals) {
        buf.clear();
        encode_value(&mut buf, v);
        let n = unsafe { k::kc_encode_int(*x, &mut out) };
        assert_eq!(&out[..n], &buf[..], "kc_encode_int({x})");
        assert_eq!(twin_encode_int(*x, &mut out), 9);
        assert_eq!(&out[..9], &buf[..]);
    }
    let n = unsafe { k::kc_encode_ints(&ints, &mut all) };
    assert_eq!(n, 9 * N);
    for (i, v) in int_vals.iter().enumerate() {
        buf.clear();
        encode_value(&mut buf, v);
        assert_eq!(&all[9 * i..9 * i + 9], &buf[..]);
    }
    let mut tricky: Vec<Vec<u8>> = emails.iter().map(|s| s.as_bytes().to_vec()).collect();
    tricky.push(vec![0, 0, 1, 0, 255, 0]);
    tricky.push(vec![]);
    for s in &tricky {
        buf.clear();
        encode_value(&mut buf, &Value::Blob(s.clone()));
        let n = unsafe { k::kc_encode_bytes(s, &mut out) };
        assert_eq!(&out[..n], &buf[..], "kc_encode_bytes");
        let n = twin_encode_bytes(s, &mut out);
        assert_eq!(&out[..n], &buf[..]);
    }
    eprintln!("keycode: Rattle == mpedb encode_value on {} ints and {} byte strings", N, tricky.len());

    table_head("2a. keycode: encode one key (4,096 keys per batch)");
    measure(cfg, "int: mpedb encode_value(&mut Vec, &Value::Int) (buf reused)", N, || {
        for v in &int_vals {
            buf.clear();
            encode_value(&mut buf, black_box(v));
            black_box(&buf);
        }
    });
    measure(cfg, "int: Rust twin over a slice, #[inline(never)]", N, || {
        for &x in &ints {
            black_box(twin_encode_int(black_box(x), &mut out));
        }
    });
    measure(cfg, "int: Rattle kc_encode_int, one call per key", N, || {
        for &x in &ints {
            black_box(unsafe { k::kc_encode_int(black_box(x), &mut out) });
        }
    });
    measure(cfg, "int: Rattle kc_encode_ints, one call per 4,096 keys", N, || {
        black_box(unsafe { k::kc_encode_ints(black_box(&ints), &mut all) });
    });
    measure(cfg, "text (~19 B email): mpedb encode_value", N, || {
        for v in &text_vals {
            buf.clear();
            encode_value(&mut buf, black_box(v));
            black_box(&buf);
        }
    });
    measure(cfg, "text: Rust twin over a slice", N, || {
        for s in &emails {
            black_box(twin_encode_bytes(black_box(s.as_bytes()), &mut out));
        }
    });
    measure(cfg, "text: Rattle kc_encode_bytes, one call per key", N, || {
        for s in &emails {
            black_box(unsafe { k::kc_encode_bytes(black_box(s.as_bytes()), &mut out) });
        }
    });
}

// ------------------------------------------------------------------ 2b. B+tree page search

/// What `check_node` + `search` would be if a proof (or a one-time validation) guaranteed the page
/// well-formed: no header check, no slot-offset check, no value-kind validation per probe, and no
/// slice bounds checks. Leaf and branch keys sit at the same place (`klen` at the cell start).
#[inline(never)]
fn search_trusted(p: &[u8], key: &[u8]) -> Result<usize, usize> {
    unsafe {
        let n = u16::from_le_bytes([*p.get_unchecked(2), *p.get_unchecked(3)]) as usize;
        let skip = if *p.get_unchecked(0) == 2 { 3 } else { 2 };
        let (mut lo, mut hi) = (0usize, n);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let so = 16 + mid * 2;
            let off = u16::from_le_bytes([*p.get_unchecked(so), *p.get_unchecked(so + 1)]) as usize;
            let kl = u16::from_le_bytes([*p.get_unchecked(off), *p.get_unchecked(off + 1)]) as usize;
            let k = p.get_unchecked(off + skip..off + skip + kl);
            match k.cmp(key) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return Ok(mid),
            }
        }
        Err(lo)
    }
}

fn int_key(x: i64) -> Vec<u8> {
    let mut b = Vec::new();
    encode_value(&mut b, &Value::Int(x));
    b
}

/// A users-shaped PK tree: 50,000 int keys, ~40-byte inline row values, built with mpedb's own
/// btree::insert on its TestStore.
fn build_tree(rows: i64) -> (TestStore, u64) {
    let mut st = TestStore::new();
    let mut root = 0u64;
    for i in 0..rows {
        let val = format!("\x02user{i}@example.com\x01{}", 20 + i % 60).into_bytes();
        root = btree::insert(&mut st, root, &int_key(i), &mut btree::Payload::Flat(&val), btree::InsertMode::Upsert)
            .expect("insert")
            .new_root;
    }
    st.commit();
    (st, root)
}

fn bench_btree(cfg: &Cfg) {
    const ROWS: i64 = 50_000;
    let (st, root) = build_tree(ROWS);
    // the pages of the tree
    let mut leaves = Vec::new();
    let mut branches = Vec::new();
    for id in 1..=st.live_pages() as u64 * 2 {
        if let Ok(p) = st.page(id) {
            match p[0] {
                1 => branches.push(id),
                2 => leaves.push(id),
                _ => {}
            }
        }
    }
    let root_page = st.page(root).unwrap();
    eprintln!(
        "btree: {} leaves, {} branches, root kind {} with {} keys",
        leaves.len(),
        branches.len(),
        root_page[0],
        u16::from_le_bytes([root_page[2], root_page[3]])
    );
    let mut rng = Rng(42);
    let keys: Vec<Vec<u8>> = (0..4096).map(|_| int_key(rng.below(ROWS as u64 + ROWS as u64 / 10) as i64)).collect();
    // probes: (page, key) pairs on real pages. Leaf probes go to the leaf that holds the key.
    let mut leaf_probes: Vec<(&[u8], &[u8])> = Vec::new();
    let mut branch_probes: Vec<(&[u8], &[u8])> = Vec::new();
    for key in &keys {
        let mut id = root;
        loop {
            let p = st.page(id).unwrap();
            if p[0] == 2 {
                leaf_probes.push((p, key));
                break;
            }
            branch_probes.push((p, key));
            let r = rref::check_and_search(p, key).unwrap();
            let idx = match r {
                Ok(i) => i + 1,
                Err(i) => i,
            };
            id = if idx == 0 {
                u64::from_le_bytes(p[8..16].try_into().unwrap())
            } else {
                let off = u16::from_le_bytes([p[16 + 2 * (idx - 1)], p[17 + 2 * (idx - 1)]]) as usize;
                let kl = u16::from_le_bytes([p[off], p[off + 1]]) as usize;
                u64::from_le_bytes(p[off + 2 + kl..off + 10 + kl].try_into().unwrap())
            };
        }
    }
    let leaf_n = leaf_probes.len();
    let branch_n = branch_probes.len();
    // ---- equality: every probe, plus every leaf and branch page against every key kind
    let enc = |r: mpedb_types::Result<std::result::Result<usize, usize>>| -> i64 {
        match r {
            Ok(Ok(i)) => i as i64,
            Ok(Err(i)) => -1 - i as i64,
            Err(_) => -1_000_000, // BT_CORRUPT in lib.rt
        }
    };
    let mut checked = 0;
    let mut keyonly_missed = 0usize;
    for &(p, key) in leaf_probes.iter().chain(branch_probes.iter()) {
        assert_eq!(enc(rref::check_and_search(p, key)), unsafe { k::bt_search(p, key) });
        assert_eq!(rref::check_and_search(p, key).unwrap(), search_trusted(p, key));
        assert_eq!(rref::check_and_search(p, key).unwrap(), rref::check_and_search_keyonly(p, key).unwrap());
        checked += 1;
    }
    // hostile pages: flip bytes in a real leaf's header, slots and cells
    let base = st.page(leaves[leaves.len() / 2]).unwrap().to_vec();
    for pos in (0..PAGE_SIZE).step_by(7) {
        for flip in [0x01u8, 0x80, 0xff] {
            let mut p = base.clone();
            p[pos] ^= flip;
            for key in keys.iter().take(4) {
                assert_eq!(enc(rref::check_and_search(&p, key)), unsafe { k::bt_search(&p, key) }, "pos {pos}");
                let (full, ko) = (enc(rref::check_and_search(&p, key)), enc(rref::check_and_search_keyonly(&p, key)));
                // key-only may miss value corruption in a probed cell, never the reverse
                assert!(ko == full || full == -1_000_000, "pos {pos}: keyonly {ko} full {full}");
                keyonly_missed += (ko != full) as usize;
                checked += 1;
            }
        }
    }
    // used_span on every page
    for id in leaves.iter().chain(branches.iter()) {
        let p = st.page(*id).unwrap();
        let (a, b) = btree::used_span(p);
        assert_eq!(unsafe { k::bt_used_span(p) }, ((a as u64) << 32) | b as u64);
    }
    eprintln!("btree: Rattle bt_search == mpedb check_node+search on {checked} (page, key) pairs, incl. corrupt pages; key-only search agrees on all valid pages and misses {keyonly_missed} value-part corruptions that full validation reports");

    table_head(&format!(
        "2b. B+tree: check_node + binary search of one page ({leaf_n} leaf probes / {branch_n} branch probes per batch)"
    ));
    measure(cfg, "leaf: mpedb check_node+search (verbatim copy)", leaf_n, || {
        for &(p, key) in &leaf_probes {
            black_box(rref::check_and_search(black_box(p), key).ok());
        }
    });
    measure(cfg, "leaf: Rust, checks a proof could remove taken out (search_trusted)", leaf_n, || {
        for &(p, key) in &leaf_probes {
            let _ = black_box(search_trusted(black_box(p), key));
        }
    });
    measure(cfg, "leaf: Rust, check_node + key-only probes (no proof needed)", leaf_n, || {
        for &(p, key) in &leaf_probes {
            black_box(rref::check_and_search_keyonly(black_box(p), key).ok());
        }
    });
    measure(cfg, "leaf: Rattle bt_search", leaf_n, || {
        for &(p, key) in &leaf_probes {
            black_box(unsafe { k::bt_search(black_box(p), key) });
        }
    });
    measure(cfg, "branch: mpedb check_node+search (verbatim copy)", branch_n, || {
        for &(p, key) in &branch_probes {
            black_box(rref::check_and_search(black_box(p), key).ok());
        }
    });
    measure(cfg, "branch: Rust search_trusted", branch_n, || {
        for &(p, key) in &branch_probes {
            let _ = black_box(search_trusted(black_box(p), key));
        }
    });
    measure(cfg, "branch: Rattle bt_search", branch_n, || {
        for &(p, key) in &branch_probes {
            black_box(unsafe { k::bt_search(black_box(p), key) });
        }
    });
    measure(cfg, "whole lookup: mpedb btree::get on TestStore (returns Vec)", keys.len(), || {
        for key in &keys {
            black_box(btree::get(&st, root, black_box(key)).ok());
        }
    });
    measure(cfg, "used_span: mpedb btree::used_span (pub)", leaves.len(), || {
        for id in &leaves {
            black_box(btree::used_span(black_box(st.page(*id).unwrap())));
        }
    });
    measure(cfg, "used_span: Rattle bt_used_span", leaves.len(), || {
        for id in &leaves {
            black_box(unsafe { k::bt_used_span(black_box(st.page(*id).unwrap())) });
        }
    });
}

// ------------------------------------------------------------------ 2c. WAL record codec

fn wal_checksum(offset: u64, body: &[u8]) -> u64 {
    let mut h = xxhash_rust::xxh3::Xxh3::new();
    h.update(&offset.to_le_bytes());
    h.update(body);
    h.digest()
}

const EMPTY_ENTRY: k::WalEntry = k::WalEntry { id: 0, enc: 0, data_off: 0, prefix_len: 0, suffix_start: 0, suffix_off: 0 };
const EMPTY_HEAD: k::WalHead = k::WalHead {
    txn_id: 0,
    n_pages: 0,
    rec_len: 0,
    catalog_root: 0,
    freelist_root: 0,
    high_water: 0,
    extent_map_root: 0,
    stored_sum: 0,
};

/// Rattle encode + Rust checksum, into `dst` (sized for the worst case). Returns the record length.
fn rattle_encode(dst: &mut [u8], offset: u64, txn: u64, ids: &[u64], flat: &[u8], roots: &k::WalRoots) -> usize {
    let n = unsafe { k::wal_encode(dst, txn, ids, flat, roots) };
    assert!(n > 0);
    let sum = wal_checksum(offset, &dst[..n]);
    dst[n..n + 8].copy_from_slice(&sum.to_le_bytes());
    n + 8
}

/// Rattle parse + Rust checksum: Some(n_pages) if the record is valid.
fn rattle_decode(buf: &[u8], offset: u64, page_count: u64, out: &mut [k::WalEntry], head: &mut k::WalHead) -> Option<usize> {
    if unsafe { k::wal_parse(buf, page_count, out, head) } != 1 {
        return None;
    }
    let rl = head.rec_len as usize;
    if wal_checksum(offset, &buf[..rl - 8]) != head.stored_sum {
        return None;
    }
    Some(head.n_pages as usize)
}

fn bench_wal(cfg: &Cfg) {
    let (st, root) = build_tree(50_000);
    let page_count = 1 << 20;
    // Real node pages of a users tree: what a point write dirties (root, branch, leaf), and a
    // bigger commit.
    let mut node_ids = Vec::new();
    for id in 1..=st.live_pages() as u64 * 2 {
        if let Ok(p) = st.page(id) {
            if p[0] == 1 || p[0] == 2 {
                node_ids.push(id);
            }
        }
    }
    let mut overflow = vec![0u8; PAGE_SIZE];
    overflow[0] = 3;
    overflow[6..8].copy_from_slice(&4080u16.to_le_bytes());
    for (i, b) in overflow[16..].iter_mut().enumerate() {
        *b = (i * 31) as u8;
    }
    let point: Vec<u64> = vec![root, node_ids[node_ids.len() / 3], node_ids[node_ids.len() / 2]];
    let commit32: Vec<u64> = node_ids.iter().step_by(node_ids.len() / 32).take(32).copied().collect();
    let cases: Vec<(&str, Vec<(u64, Vec<u8>)>)> = vec![
        ("point write: 3 node pages", point.iter().map(|&id| (id, st.page(id).unwrap().to_vec())).collect()),
        ("32 node pages", commit32.iter().map(|&id| (id, st.page(id).unwrap().to_vec())).collect()),
        ("bulk blob: 16 full overflow pages", (0..16).map(|i| (100_000 + i, overflow.clone())).collect()),
    ];
    let roots = k::WalRoots { catalog_root: 7, freelist_root: 9, high_water: 123_456, extent_map_root: 0 };
    let offset = 4096 * 3;
    for (label, pages) in &cases {
        let refs: Vec<(u64, &[u8])> = pages.iter().map(|(id, p)| (*id, &p[..])).collect();
        let ids: Vec<u64> = pages.iter().map(|(id, _)| *id).collect();
        let flat: Vec<u8> = pages.iter().flat_map(|(_, p)| p.iter().copied()).collect();
        let rust = encode_wal_record(offset, 77, &refs, 7, 9, 123_456, 0);
        let mut dst = vec![0u8; WAL_RECORD_FIXED + pages.len() * WAL_PAGE_ENTRY];
        let n = rattle_encode(&mut dst, offset, 77, &ids, &flat, &roots);
        assert_eq!(&dst[..n], &rust[..], "wal encode bytes differ ({label})");
        // decode equality: valid record, every truncation, and byte flips
        let mut out = vec![EMPTY_ENTRY; pages.len()];
        let mut head = EMPTY_HEAD;
        let same = |buf: &[u8], out: &mut [k::WalEntry], head: &mut k::WalHead| {
            let r = decode_wal_record(buf, offset, page_count);
            let a = rattle_decode(buf, offset, page_count, out, head);
            assert_eq!(r.is_some(), a.is_some());
            if let Some(rec) = r {
                assert_eq!(rec.pages.len(), a.unwrap());
                assert_eq!((rec.txn_id, rec.len), (head.txn_id, head.rec_len));
                assert_eq!(
                    (rec.catalog_root, rec.freelist_root, rec.high_water, rec.extent_map_root),
                    (head.catalog_root, head.freelist_root, head.high_water, head.extent_map_root)
                );
                for (k, (id, img)) in rec.pages.iter().enumerate() {
                    let e = &out[k];
                    assert_eq!(*id, e.id);
                    let mut x = vec![0u8; PAGE_SIZE];
                    img.write_into(&mut x);
                    let mut y = vec![0u8; PAGE_SIZE];
                    if e.enc == 0 {
                        y.copy_from_slice(&buf[e.data_off..e.data_off + PAGE_SIZE]);
                        assert!(matches!(img, WalPageImg::Full(_)));
                    } else {
                        y[..e.prefix_len].copy_from_slice(&buf[e.data_off..e.data_off + e.prefix_len]);
                        y[e.suffix_start..].copy_from_slice(&buf[e.suffix_off..e.suffix_off + PAGE_SIZE - e.suffix_start]);
                    }
                    assert_eq!(x, y);
                }
            }
        };
        same(&rust, &mut out, &mut head);
        for cut in 0..rust.len() {
            same(&rust[..cut], &mut out, &mut head);
        }
        for pos in (0..rust.len()).step_by(3) {
            let mut b = rust.clone();
            b[pos] ^= 0x5a;
            same(&b, &mut out, &mut head);
        }
        eprintln!("wal ({label}): {} bytes; Rattle encode == mpedb byte for byte; decode agrees on the record, {} truncations and {} flips", rust.len(), rust.len(), rust.len().div_ceil(3));
    }

    table_head("2c. WAL record codec (one record per op)");
    for (ci, (label, pages)) in cases.iter().enumerate() {
        if cfg.wal_case.is_some_and(|c| c != ci) {
            continue;
        }
        let refs: Vec<(u64, &[u8])> = pages.iter().map(|(id, p)| (*id, &p[..])).collect();
        let ids: Vec<u64> = pages.iter().map(|(id, _)| *id).collect();
        let flat: Vec<u8> = pages.iter().flat_map(|(_, p)| p.iter().copied()).collect();
        let rec = encode_wal_record(offset, 77, &refs, 7, 9, 123_456, 0);
        let mut dst = vec![0u8; WAL_RECORD_FIXED + pages.len() * WAL_PAGE_ENTRY];
        let mut out = vec![EMPTY_ENTRY; pages.len()];
        let mut head = EMPTY_HEAD;
        let reps = 64;
        println!("| *{label}, record {} B* | | | | | |", rec.len());
        measure(cfg, "encode: mpedb encode_wal_record (incl. xxh3, Vec)", reps, || {
            for _ in 0..reps {
                black_box(encode_wal_record(offset, 77, black_box(&refs), 7, 9, 123_456, 0));
            }
        });
        measure(cfg, "encode: Rattle wal_encode + Rust xxh3", reps, || {
            for _ in 0..reps {
                black_box(rattle_encode(&mut dst, offset, 77, black_box(&ids), &flat, &roots));
            }
        });
        measure(cfg, "encode/decode: the xxh3 alone (Rust)", reps, || {
            for _ in 0..reps {
                black_box(wal_checksum(offset, black_box(&rec[..rec.len() - 8])));
            }
        });
        measure(cfg, "decode: mpedb decode_wal_record (incl. xxh3, Vec)", reps, || {
            for _ in 0..reps {
                black_box(decode_wal_record(black_box(&rec), offset, page_count).map(|r| r.pages.len()));
            }
        });
        measure(cfg, "decode: Rattle wal_parse + Rust xxh3", reps, || {
            for _ in 0..reps {
                black_box(rattle_decode(black_box(&rec), offset, page_count, &mut out, &mut head));
            }
        });
        measure(cfg, "decode: Rattle wal_parse alone (structure, no checksum)", reps, || {
            for _ in 0..reps {
                black_box(unsafe { k::wal_parse(black_box(&rec), page_count, &mut out, &mut head) });
            }
        });
    }
}

// ------------------------------------------------------------------ misc: what part 4 prices

fn bench_misc(cfg: &Cfg) {
    table_head("4. Checks on the read path, priced alone");
    // mpedb's meta slot checksum: xxh3_64 over the 112 logical bytes (shm/pages.rs read_meta_slot)
    let mut meta = [0u8; 112];
    for (i, b) in meta.iter_mut().enumerate() {
        *b = (i * 13) as u8;
    }
    const N: usize = 4096;
    measure(cfg, "xxh3_64 of one 112-byte meta slot (read_meta_slot)", N, || {
        for i in 0..N {
            meta[0] = i as u8;
            black_box(xxhash_rust::xxh3::xxh3_64(black_box(&meta)));
        }
    });
    // the 9-byte key compare inside search: slice cmp (memcmp call) against an inlined compare
    let mut rng = Rng(7);
    let keys: Vec<[u8; 9]> = (0..N).map(|_| {
        let mut k = [1u8; 9];
        k[1..].copy_from_slice(&(rng.below(50_000) ^ (1 << 63)).to_be_bytes());
        k
    }).collect();
    let probe = keys[17];
    measure(cfg, "9-byte key compare: <[u8]>::cmp (memcmp)", N, || {
        for k in &keys {
            black_box(black_box(&k[..]).cmp(black_box(&probe[..])));
        }
    });
    measure(cfg, "9-byte key compare: big-endian u64 + byte, inlined", N, || {
        for k in &keys {
            let a = black_box(k);
            let b = black_box(&probe);
            let x = (a[0], u64::from_be_bytes(a[1..9].try_into().unwrap()));
            let y = (b[0], u64::from_be_bytes(b[1..9].try_into().unwrap()));
            black_box(x.cmp(&y));
        }
    });
}

// ------------------------------------------------------------------ main

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let quick = args.iter().any(|a| a == "--quick");
    // --p: ask for P cores (QoS user-interactive); --e: E cores only (QoS background, as
    // `taskpolicy -c background`). Every row reports where its batches ran.
    let qos = if args.iter().any(|a| a == "--p") {
        unsafe { pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) };
        "user-interactive (P preferred)"
    } else if args.iter().any(|a| a == "--e") {
        unsafe { pthread_set_qos_class_self_np(QOS_CLASS_BACKGROUND, 0) };
        "background (E only)"
    } else {
        "default"
    };
    let what = args.iter().find(|a| !a.starts_with("--")).cloned().unwrap_or_else(|| "all".into());
    let wal_case = what.strip_prefix("wal").and_then(|n| n.parse().ok());
    let cfg = Cfg { batches: if quick { 200 } else { 2000 }, budget: if quick { 0.25 } else { 1.5 }, wal_case };
    // start the Rattle runtime outside every measurement
    unsafe { k::b0_noop() };
    println!("## bench0 {what} (batches up to {}; QoS {qos}; {} E cores = cpu 0..{}; pid {})", cfg.batches, n_ecores(), n_ecores(), std::process::id());
    let all = what == "all";
    if all || what == "call" {
        bench_call(&cfg);
    }
    if all || what == "keycode" {
        bench_keycode(&cfg);
    }
    if all || what == "btree" {
        bench_btree(&cfg);
    }
    if all || what == "misc" {
        bench_misc(&cfg);
    }
    if all || what.starts_with("wal") {
        bench_wal(&cfg);
    }
    #[allow(static_mut_refs)]
    let cpus = unsafe { CPUS.take().unwrap_or_default() };
    println!();
    println!("cores seen after each batch (cpu number: batches): {cpus:?}");
}
