//! WLOCK2: a discrete-event simulation of writer-lock designs for N looping writers.
//!
//! It compares designs under one set of assumed costs; it is not a benchmark, and its absolute
//! numbers are only as good as the costs below. Costs, in ns (defaults near the recorded mp-1 and
//! mp-16 cells of docs/WLOCK1.md §6 and the probes of §2): a section, the time between two
//! sections, the extra cost of a section that follows another process's (cache misses), the wake
//! system call for the waker, and the delay until a woken process runs (log-normal, plus a rare
//! long tail for a core that is busy).
//!
//!   rustc -O --edition 2021 sim.rs && ./sim [ms] [hold] [outside] [migrate] [wake call] [wake delay]
//!
//! Designs:
//!   0006      wake one, the woken waiter looks once and sleeps again
//!   wake-all  0006, every sleeper woken
//!   respin    0006, and a woken waiter spins before it sleeps again
//!   fifo      every release hands the lock to the longest waiter
//!   heir      one shared slot: a woken waiter that finds the lock held asks for it there, and the
//!             next release hands it over; the kernel chooses whom to wake
//!   queue     patch 0007: a queue slot per waiter; a release wakes the next waiter in turn and
//!             leaves the lock free; a waiter that is awake asks, and the next release reserves the
//!             lock for it (simulated as handing it over: nobody dies or is late here)
use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

#[derive(Clone, Copy, PartialEq, Debug)]
enum D { P6, All, Respin, Fifo, Heir, Queue }

#[derive(Clone, Copy, PartialEq, Debug)]
enum S { Out, Spin, Enter, Asleep, Waking, In }

#[derive(Clone, Copy, Debug)]
enum E { Try, SpinEnd, Sleep, Wake, Timeout, Release }

struct Rng(u64);
impl Rng {
    fn f(&mut self) -> f64 {
        self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn norm(&mut self) -> f64 {
        (-2.0 * self.f().max(1e-12).ln()).sqrt() * (std::f64::consts::TAU * self.f()).cos()
    }
    fn jit(&mut self, x: f64) -> u64 { (x * (0.2 * self.norm()).exp()) as u64 }
}

struct P { s: S, gen: u32, start: u64, slept: bool, asked: bool, to: u64, seq: u64, pending: bool }

struct Out { ops: u64, lat: Vec<u64>, wakes: u64, won: u64, min: u64, max: u64 }

struct Sim { q: BinaryHeap<Reverse<(u64, u64, usize, u32, u8)>>, n: u64, r: Rng }
const EV: [E; 6] = [E::Try, E::SpinEnd, E::Sleep, E::Wake, E::Timeout, E::Release];
impl Sim {
    fn at(&mut self, t: u64, p: usize, g: u32, e: usize) { self.n += 1; self.q.push(Reverse((t, self.n, p, g, e as u8))) }
}

struct Cost { hold: f64, out: f64, mig: f64, call: f64, wake: f64 }

fn run(d: D, n: usize, ms: u64, c: &Cost, seed: u64) -> Out {
    let mut sm = Sim { q: BinaryHeap::new(), n: 0, r: Rng(seed) };
    let mut ps: Vec<P> = (0..n).map(|_| P { s: S::Out, gen: 0, start: 0, slept: false, asked: false, to: 1_000_000, seq: 0, pending: false }).collect();
    let (mut owner, mut wait, mut last) = (None::<usize>, false, usize::MAX);
    let mut fifo: VecDeque<usize> = VecDeque::new(); // sleepers on the word, in the kernel's order
    let mut heir = None::<usize>;
    let mut cur = 0usize;
    let mut stamp = 0u64;
    let mut ops = vec![0u64; n];
    let (mut lat, mut wakes, mut won) = (vec![], 0u64, 0u64);
    let spin0 = 1_000u64;
    let respin = 12_000u64;
    for p in 0..n { sm.at(p as u64 * 400, p, 0, 0); ps[p].start = p as u64 * 400; }
    let end = ms * 1_000_000;
    while let Some(Reverse((t, _, p, g, e))) = sm.q.pop() {
        if t > end { break }
        if g != ps[p].gen { continue }
        // take the lock for p at time t
        macro_rules! take { ($p:expr, $t:expr, $w:expr) => {{
            let p = $p;
            owner = Some(p); wait = $w;
            ps[p].gen += 1; ps[p].s = S::In; ps[p].asked = false;
            if heir == Some(p) { heir = None }
            let h = c.hold + if last != p { c.mig } else { 0.0 };
            last = p;
            let dt = sm.r.jit(h).max(200);
            let g = ps[p].gen; sm.at($t + dt, p, g, 5);
        }}}
        macro_rules! wake { ($p:expr, $t:expr) => {{
            let p = $p;
            wakes += 1;
            let tail = if sm.r.f() < 0.003 { 200_000.0 * sm.r.f() } else { 0.0 };
            let dt = (c.wake * (0.5 * sm.r.norm()).exp() + tail) as u64;
            ps[p].gen += 1; ps[p].s = S::Waking; ps[p].pending = true;
            let g = ps[p].gen; sm.at($t + dt, p, g, 3);
        }}}
        match EV[e as usize] {
            E::Try => {
                if owner.is_none() { let w = ps[p].slept; if ps[p].pending { won += 1; ps[p].pending = false } take!(p, t, w); continue }
                if d == D::Queue && ps[p].slept { ps[p].asked = true; wait = true }
                if d == D::Heir && ps[p].slept && heir.is_none() { heir = Some(p); wait = true }
                ps[p].pending = false;
                ps[p].gen += 1; ps[p].s = S::Spin;
                let s = if !ps[p].slept { spin0 } else if matches!(d, D::P6 | D::All | D::Fifo) { 0 } else { respin };
                let g = ps[p].gen; sm.at(t + s, p, g, 1);
            }
            E::SpinEnd => {
                wait = true; stamp = stamp.max(1); ps[p].gen += 1; ps[p].s = S::Enter;
                let g = ps[p].gen; let dt = sm.r.jit(400.0); sm.at(t + dt, p, g, 2);
            }
            E::Sleep => {
                ps[p].slept = true;
                if owner.is_none() || (!wait && d != D::Queue) { let g = ps[p].gen; sm.at(t, p, g, 0); continue }
                if d == D::Queue { wait = true }
                ps[p].gen += 1; ps[p].s = S::Asleep; ps[p].seq = stamp;
                if d != D::Queue && !(d == D::Heir && heir == Some(p)) { fifo.push_back(p) }
                let g = ps[p].gen; sm.at(t + ps[p].to, p, g, 4);
            }
            E::Wake => { let g = ps[p].gen; sm.at(t, p, g, 0) }
            E::Timeout => {
                fifo.retain(|&x| x != p);
                ps[p].gen += 1; let g = ps[p].gen; ps[p].s = S::Waking; sm.at(t + c.wake as u64, p, g, 0);
            }
            E::Release => {
                lat.push(t - ps[p].start); ops[p] += 1;
                let mut cost = 0.0;
                ps[p].slept = false; ps[p].s = S::Out; ps[p].gen += 1;
                owner = None;
                let mut given = false;
                if wait {
                    let next = |f: &dyn Fn(&P) -> bool, cur: usize| (0..n).map(|k| (cur + k) % n).find(|&k| f(&ps[k]));
                    match d {
                        D::P6 | D::Respin | D::Heir => {
                            if let Some(h) = heir.filter(|_| d == D::Heir) {
                                heir = None; given = true;
                                if ps[h].s == S::Asleep { cost = c.call; wake!(h, t); ps[h].pending = false;
                                    // the lock is the heir's while it wakes
                                    owner = Some(h); ps[h].gen += 1; let dt = c.wake as u64;
                                    let f = t + dt; take!(h, f, true);
                                } else { take!(h, t + 60, true) }
                            } else { wait = false; cost = c.call; if let Some(x) = fifo.pop_front() { wake!(x, t) } }
                        }
                        D::All => { wait = false; cost = c.call + 600.0 * fifo.len() as f64; while let Some(x) = fifo.pop_front() { wake!(x, t) } }
                        D::Fifo => { if let Some(x) = fifo.pop_front() { given = true; cost = c.call; wakes += 1; won += 1;
                                let dt = (c.wake * (0.5 * sm.r.norm()).exp()) as u64; take!(x, t + dt, true) } else { wait = false } }
                        D::Queue => {
                            if let Some(h) = next(&|q| q.asked, cur) {
                                given = true; cur = (h + 1) % n;
                                let idle = if ps[h].s == S::Asleep { cost = c.call; wakes += 1; c.wake as u64 } else { 60 };
                                take!(h, t + idle, true)
                            } else {
                                wait = false;
                                if let Some(h) = next(&|q| q.s == S::Asleep, cur) { cur = (h + 1) % n; cost = c.call; wake!(h, t) }
                            }
                        }
                    }
                }
                // a spinner sees the free word first
                if !given { for k in 0..n { if ps[k].s == S::Spin { ps[k].gen += 1; let g = ps[k].gen; let dt = 40 + (sm.r.f() * 80.0) as u64; sm.at(t + dt, k, g, 0) } } }
                let dt = sm.r.jit(c.out) + cost as u64;
                ps[p].start = t + dt; let g = ps[p].gen; sm.at(t + dt, p, g, 0);
            }
        }
    }
    lat.sort_unstable();
    Out { ops: lat.len() as u64, lat, wakes, won, min: *ops.iter().min().unwrap(), max: *ops.iter().max().unwrap() }
}

fn main() {
    let a: Vec<f64> = std::env::args().skip(1).map(|x| x.parse().unwrap()).collect();
    let g = |i: usize, d: f64| a.get(i).copied().unwrap_or(d);
    let ms = g(0, 2000.0) as u64;
    let c = Cost { hold: g(1, 2000.0), out: g(2, 800.0), mig: g(3, 1500.0), call: g(4, 1500.0), wake: g(5, 12_000.0) };
    println!("costs ns: section {} outside {} migration +{} wake call {} wake delay {}; {ms} ms simulated", c.hold, c.out, c.mig, c.call, c.wake);
    println!("| design | N | sections/s | p50 us | p99 us | p99.9 us | max us | wakes won | busiest/least busy |\n|---|--:|--:|--:|--:|--:|--:|--:|--:|");
    for n in [1usize, 2, 4, 8, 16] {
        for (d, name) in [(D::P6, "0006"), (D::All, "wake-all"), (D::Respin, "respin"), (D::Fifo, "fifo"), (D::Heir, "heir"), (D::Queue, "queue")] {
            let o = run(d, n, ms, &c, 0x9e3779b97f4a7c15);
            let q = |p: f64| o.lat[((o.lat.len() as f64 * p) as usize).min(o.lat.len() - 1)] as f64 / 1e3;
            // a woken heir or queue waiter is given the lock later, which `won` does not count
            let won = if matches!(d, D::Heir | D::Queue) { "-".into() } else { format!("{:.0} %", 100.0 * o.won as f64 / o.wakes.max(1) as f64) };
            println!("| {name} | {n} | {:.0} | {:.0} | {:.0} | {:.0} | {:.0} | {} | {:.2} |", o.ops as f64 / ms as f64 * 1e3,
                q(0.5), q(0.99), q(0.999), q(1.0), won, o.max as f64 / o.min.max(1) as f64);
        }
    }
}
