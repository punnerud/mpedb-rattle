//! WLOCK2: the SQLite control for `mpedb stress --mode incr --durability none`. A copy of WLOCK1's
//! that also writes every latency, in ns, to `$WLOCK2_LAT_DIR/<pid>.lat`.
//!
//! The same shape as mpedb's harness (crates/mpedb-cli/src/stress.rs): the
//! parent seeds 64 counters, starts N writer processes (this binary again),
//! each runs `UPDATE ctr SET v = v + 1 WHERE id = ?` in autocommit on a random
//! key until its deadline and reports ops and its own p50/p99 per-op latency
//! in µs. The parent prints throughput (ops over the wall time from the first
//! spawn to the last exit, as mpedb's does), the median child's p50, the worst
//! child's p99, and checks that the sum of the counters equals the ops.
//!
//! SQLite is configured as mpedb-bench's none-class control (eng_sqlite.rs):
//! `journal_mode=MEMORY`, `synchronous=OFF`, `busy_timeout` 60 s, a STRICT
//! table, a cached prepared statement, one connection per process.
//!
//!   sqlite-incr --dir D --workers N --secs S

use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const KEYS: i64 = 64;

fn open(path: &Path) -> Connection {
    let c = Connection::open(path).unwrap();
    c.busy_timeout(Duration::from_secs(60)).unwrap();
    c.pragma_update(None, "journal_mode", "MEMORY").unwrap();
    c.pragma_update(None, "synchronous", "OFF").unwrap();
    c
}

fn arg(args: &[String], name: &str) -> String {
    let i = args.iter().position(|a| a == name).unwrap_or_else(|| panic!("missing {name}"));
    args[i + 1].clone()
}

fn child(path: &Path, secs: u64, id: u64) {
    let c = open(path);
    let mut st = c.prepare_cached("UPDATE ctr SET v = v + 1 WHERE id = ?1").unwrap();
    let mut rng = (id + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let deadline = Instant::now() + Duration::from_secs(secs);
    let mut lats: Vec<u64> = Vec::with_capacity(1 << 22);
    let mut ops = 0u64;
    while Instant::now() < deadline {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        let key = (rng % KEYS as u64) as i64;
        let t0 = Instant::now();
        let n = st.execute(params![key]).unwrap();
        assert_eq!(n, 1);
        lats.push(t0.elapsed().as_nanos() as u64);
        ops += 1;
    }
    if let Some(dir) = std::env::var_os("WLOCK2_LAT_DIR") {
        let raw: Vec<u8> = lats.iter().flat_map(|l| l.to_le_bytes()).collect();
        std::fs::write(Path::new(&dir).join(format!("{}.lat", std::process::id())), raw).unwrap();
    }
    lats.iter_mut().for_each(|l| *l /= 1000);
    lats.sort_unstable();
    let (p50, p99, max) = if lats.is_empty() {
        (0, 0, 0)
    } else {
        (lats[lats.len() / 2], lats[(lats.len() * 99 / 100).min(lats.len() - 1)], lats[lats.len() - 1])
    };
    println!("STATS ops={ops} p50={p50} p99={p99} latmax={max}");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = PathBuf::from(arg(&args, "--dir"));
    let secs: u64 = arg(&args, "--secs").parse().unwrap();
    let path = dir.join("incr.sqlite3");
    if args.iter().any(|a| a == "--child") {
        child(&path, secs, arg(&args, "--id").parse().unwrap());
        return;
    }
    let workers: u64 = arg(&args, "--workers").parse().unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    for sfx in ["", "-journal", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{sfx}", path.display()));
    }
    {
        let c = open(&path);
        c.execute_batch("CREATE TABLE ctr (id INTEGER PRIMARY KEY, v INTEGER NOT NULL) STRICT").unwrap();
        let tx = c.unchecked_transaction().unwrap();
        for i in 0..KEYS {
            tx.execute("INSERT INTO ctr (id, v) VALUES (?1, 0)", params![i]).unwrap();
        }
        tx.commit().unwrap();
    }
    let exe = std::env::current_exe().unwrap();
    let start = Instant::now();
    let kids: Vec<_> = (0..workers)
        .map(|k| {
            Command::new(&exe)
                .args(["--child", "--dir"])
                .arg(&dir)
                .args(["--secs", &secs.to_string(), "--id", &k.to_string()])
                .stdout(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    let (mut ops, mut p50s, mut p99s, mut lmax) = (0u64, vec![], vec![], 0u64);
    for (k, kid) in kids.into_iter().enumerate() {
        let out = kid.wait_with_output().unwrap();
        assert!(out.status.success(), "child {k} failed: {:?}", out.status);
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            if let Some(s) = line.strip_prefix("STATS ") {
                let f = |name: &str| -> u64 {
                    s.split(' ')
                        .find_map(|kv| kv.strip_prefix(&format!("{name}=")[..]))
                        .unwrap()
                        .parse()
                        .unwrap()
                };
                ops += f("ops");
                p50s.push(f("p50"));
                p99s.push(f("p99"));
                lmax = lmax.max(f("latmax"));
                println!("child {k}: ops={} p50={}µs p99={}µs max={}µs", f("ops"), f("p50"), f("p99"), f("latmax"));
            }
        }
    }
    let elapsed = start.elapsed().as_secs_f64();
    let c = open(&path);
    let sum: i64 = c.query_row("SELECT sum(v) FROM ctr", [], |r| r.get(0)).unwrap();
    println!("sqlite incr: workers={workers} secs={secs} ops={ops} throughput={:.0} ops/s", ops as f64 / elapsed);
    p50s.sort_unstable();
    p99s.sort_unstable();
    println!(
        "latency: p50={}µs (median child) p99={}µs (worst child) max={lmax}µs",
        p50s[p50s.len() / 2],
        p99s[p99s.len() - 1]
    );
    if sum as u64 == ops {
        println!("verify: ok");
    } else {
        println!("VERIFY FAILED: sum {sum} != ops {ops}");
        std::process::exit(1);
    }
}
