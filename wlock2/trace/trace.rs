//! WLOCK2: event counts for patch 0006's acquire/release loop, with real processes.
//!
//! N processes share one mapped word and run 0006's loop (copied from `word_lock::acquire` and
//! `release`, without the owner check, since nothing dies here) around a short busy section. What
//! is counted is how often a woken waiter finds the lock taken again, and by whom. Counts and
//! ratios, not latencies: they say what the protocol does, and they hold on a busy machine, where
//! times do not.
//!
//!   rustc -O --edition 2021 trace.rs && ./trace <dir> <processes> <ms> <hold ns> <outside ns> [respin loads]
//!
//! `respin` (default 0, as 0006): loads of the word a woken waiter makes before it sleeps again.
use std::sync::atomic::{fence, AtomicU64, Ordering::*};
use std::time::{Duration, Instant};

extern "C" {
    fn __ulock_wait(op: u32, addr: *mut u64, val: u64, us: u32) -> i32;
    fn __ulock_wake(op: u32, addr: *mut u64, val: u64) -> i32;
    fn mmap(a: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8;
}
const OP: u32 = 6 | 0x0100_0000; // UL_COMPARE_AND_WAIT64_SHARED | ULF_NO_ERRNO
const ETIMEDOUT: i32 = 60;
const WAIT: u64 = 1 << 46;

fn busy(ns: u64) {
    let t = Instant::now();
    while (t.elapsed().as_nanos() as u64) < ns {
        std::hint::spin_loop();
    }
}

#[derive(Default)]
struct C {
    ops: u64,
    slept: u64,
    wakes: u64,
    won: u64,
    lost_to_waker: u64,
    lost_to_other: u64,
    timeouts: u64,
    changed: u64,
    rounds: Vec<u64>,
    runs: u64,
}

fn child(path: &str, id: u64, ms: u64, hold: u64, out: u64, respin: u32) {
    use std::os::unix::io::AsRawFd;
    let f = std::fs::OpenOptions::new().read(true).write(true).open(path).unwrap();
    let m = unsafe { mmap(std::ptr::null_mut(), 16384, 3, 1, f.as_raw_fd(), 0) } as *const AtomicU64;
    let (w, last, released_by) = unsafe { (&*m, &*m.add(32), &*m.add(33)) };
    let mut c = C::default();
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        // ---- 0006's acquire
        let (mut spins, mut contended, mut sleep, mut rounds) = (0u32, false, 1000u32, 0u64);
        let mut budget = 64;
        let mut woken = false;
        loop {
            let v = w.load(Relaxed);
            if v == 0 {
                if w.compare_exchange(0, if contended { id | WAIT } else { id }, Acquire, Relaxed).is_ok() {
                    if woken {
                        c.won += 1;
                    }
                    break;
                }
                continue;
            }
            if spins < budget {
                spins += 1;
                std::hint::spin_loop();
                continue;
            }
            if woken {
                // woken by a release, and somebody holds the lock again
                if v & !WAIT == released_by.load(Relaxed) {
                    c.lost_to_waker += 1
                } else {
                    c.lost_to_other += 1
                }
                woken = false;
            }
            if v & WAIT == 0 && w.compare_exchange(v, v | WAIT, Relaxed, Relaxed).is_err() {
                continue;
            }
            contended = true;
            rounds += 1;
            let rc = unsafe { __ulock_wait(OP, w.as_ptr(), v | WAIT, sleep) };
            if rc == -ETIMEDOUT {
                c.timeouts += 1;
                if w.load(Relaxed) == v | WAIT {
                    sleep = (sleep * 2).min(16000);
                }
            } else if w.load(Relaxed) == v | WAIT {
                c.changed += 1; // the same owner is back already, WAIT set again
                c.wakes += 1;
                woken = true;
            } else {
                c.wakes += 1;
                woken = true;
            }
            (spins, budget) = (0, respin);
        }
        // ---- in the section
        fence(SeqCst);
        c.runs += (last.swap(id, Relaxed) != id) as u64;
        busy(hold);
        // ---- 0006's release
        let mut cur = id;
        while let Err(now) = w.compare_exchange(cur, 0, Release, Relaxed) {
            cur = now;
        }
        if cur & WAIT != 0 {
            released_by.store(id, Relaxed);
            unsafe { __ulock_wake(OP, w.as_ptr(), 0) };
        }
        c.ops += 1;
        if rounds > 0 {
            c.slept += 1;
            c.rounds.push(rounds);
        }
        busy(out);
    }
    c.rounds.sort_unstable();
    let r = |p: usize| c.rounds.get(c.rounds.len() * p / 100).copied().unwrap_or(0);
    println!(
        "C {} {} {} {} {} {} {} {} {} {} {} {}",
        c.ops, c.slept, c.wakes, c.won, c.lost_to_waker, c.lost_to_other, c.timeouts, c.runs,
        c.rounds.iter().sum::<u64>(), r(50), r(99), c.rounds.last().unwrap_or(&0)
    );
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let n = |i: usize| a[i].parse::<u64>().unwrap();
    if a[1] == "--child" {
        return child(&a[2], n(3), n(4), n(5), n(6), n(7) as u32);
    }
    let path = format!("{}/wlock2-trace.map", a[1]);
    std::fs::write(&path, vec![0u8; 16384]).unwrap();
    let respin = a.get(6).cloned().unwrap_or("0".into());
    let kids: Vec<_> = (1..=n(2))
        .map(|i| {
            std::process::Command::new(&a[0])
                .args(["--child", &path, &i.to_string(), &a[3], &a[4], &a[5], &respin])
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    let mut t = vec![0u64; 9];
    let (mut p50, mut p99, mut max) = (vec![], vec![], 0);
    for k in kids {
        let o = k.wait_with_output().unwrap();
        let s = String::from_utf8_lossy(&o.stdout);
        let v: Vec<u64> = s.trim().split(' ').skip(1).map(|x| x.parse().unwrap()).collect();
        (0..9).for_each(|i| t[i] += v[i]);
        p50.push(v[9]);
        p99.push(v[10]);
        max = max.max(v[11]);
    }
    let _ = std::fs::remove_file(&path);
    p50.sort_unstable();
    p99.sort_unstable();
    let pc = |x: u64, y: u64| 100.0 * x as f64 / y.max(1) as f64;
    println!(
        "processes={} respin={respin}: acquires={} of them slept={} ({:.1} %); sections per ownership run={:.1}",
        a[2], t[0], t[1], pc(t[1], t[0]), t[0] as f64 / t[7].max(1) as f64
    );
    println!(
        "  wakes={}: won the lock {:.0} %, lost it to the releaser that woke it {:.0} %, to another process {:.0} %; timed-out sleeps={}",
        t[2], pc(t[3], t[2]), pc(t[4], t[2]), pc(t[5], t[2]), t[6]
    );
    println!(
        "  sleeps per acquire that slept: mean {:.1}, median child's p50 {} and p99 {}, max {max}",
        t[8] as f64 / t[1].max(1) as f64, p50[p50.len() / 2], p99[p99.len() / 2]
    );
}
