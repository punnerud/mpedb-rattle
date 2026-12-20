//! WLOCK1: an explicit-state model checker for mpedb's writer lock on macOS.
//!
//! It explores every interleaving of N processes (each with 1-2 writer
//! threads), a reader, and the faults: SIGKILL at any step (the pid is then
//! reused by a new process), exec at any step, and the spurious boot reinit.
//! A process is either a WLOCK1 build (the lock word, `flock(LOCK_SH)` once)
//! or an older FLD-2 build (`flock(LOCK_EX)` per transaction) attached to the
//! same file. See docs/WLOCK1.md §5 for the model, the correspondence table
//! to the Rust code, and what this does and does not show.
//!
//! Safety, checked in every reachable state or on every transition:
//!   ME   at most one thread, over all processes, is in the writer section;
//!   SEQ  every publish is `newest + 1`, and the newest valid meta slot is the
//!        number of publishes (no lost and no duplicated commit);
//!   RD   a reader accepts only a complete, published snapshot;
//!   REC  a writer that enters after a writer died in its section runs the
//!        owner-death recovery first;
//!   POI  no publish once the lock is POISONed.
//! Liveness, over the graph without fault transitions:
//!   PROG from every reachable state not POISONed, some commit is reachable
//!        (no wedge: a dead owner is always taken over);
//!   PROG/t the same per writer thread, reported per kind.
//!
//! `wlock1-model` runs the standard configurations and the bug injections and
//! exits non-zero if a configuration's verdict differs from what it expects.

use std::collections::HashMap;
use std::time::Instant;

const MAXP: usize = 3;
const MAXT: usize = 2;
const INC: u8 = 4; // incarnations per pid slot (identities = pid × start time)

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
enum Pc {
    #[default]
    Idle,
    /// waiting for the process-local ERRORCHECK mutex
    Local,
    /// WLOCK1: `flock(LOCK_SH)` once per process (`hold_shared`)
    Sh,
    /// `word.load()`
    Load,
    /// `CAS(0 → me [| WAIT])`
    CasFree,
    /// `CAS(seen → seen | WAIT)`
    SetWait,
    /// `__ulock_wait(held)` with a timeout
    Sleep,
    /// after the sleep: `word.load() == held` ?
    Check,
    /// `owner_dead(held)` (the sysctl)
    Live,
    /// `CAS(held → me | WAIT)` takeover
    Take,
    /// FLD-2: `flock(LOCK_EX)`
    OldEx,
    /// post_acquire: `dirty.load()`
    Post1,
    /// post_acquire: act on what was read
    Post2,
    /// commit: read the newest valid meta
    C1,
    /// commit: write the meta body into the alternate slot
    C2,
    /// commit: write the checksum (publish)
    C3,
    /// writer_unlock: `CAS(dirty 1 → 0)`
    C4,
    /// release exclusion: the word CAS (WLOCK1) or `flock(LOCK_UN)` (FLD-2)
    Rel,
    /// unlock the local mutex
    Unl,
}

const PCS: [Pc; 19] = [
    Pc::Idle,
    Pc::Local,
    Pc::Sh,
    Pc::Load,
    Pc::CasFree,
    Pc::SetWait,
    Pc::Sleep,
    Pc::Check,
    Pc::Live,
    Pc::Take,
    Pc::OldEx,
    Pc::Post1,
    Pc::Post2,
    Pc::C1,
    Pc::C2,
    Pc::C3,
    Pc::C4,
    Pc::Rel,
    Pc::Unl,
];

/// A state packed into bytes: what the visited set and the graph store.
type Key = [u8; 14 + MAXP * (2 + 2 * MAXT)];

fn pack(s: &St) -> Key {
    let mut k = [0u8; 14 + MAXP * (2 + 2 * MAXT)];
    let g = [
        s.w,
        s.dirty,
        s.slots[0].0,
        s.slots[0].1,
        s.slots[1].0,
        s.slots[1].1,
        s.ex,
        s.sh,
        s.committed,
        s.need_rec as u8,
        s.rd.0,
        s.rd.1,
        s.rd.2,
        s.faults << 4 | s.execs,
    ];
    k[..14].copy_from_slice(&g);
    let mut i = 14;
    for p in &s.pr {
        k[i] = p.inc;
        k[i + 1] = p.local;
        i += 2;
        for t in &p.th {
            let pc = PCS.iter().position(|&x| x == t.pc).unwrap() as u8;
            k[i] = pc | (t.tgt as u8) << 5 | (t.cont as u8) << 6 | (t.try_ as u8) << 7;
            k[i + 1] = t.reg;
            i += 2;
        }
    }
    k
}

fn unpack(k: &Key) -> St {
    let mut s = St {
        w: k[0],
        dirty: k[1],
        slots: [(k[2], k[3]), (k[4], k[5])],
        ex: k[6],
        sh: k[7],
        committed: k[8],
        need_rec: k[9] != 0,
        rd: (k[10], k[11], k[12]),
        faults: k[13] >> 4,
        execs: k[13] & 15,
        ..St::default()
    };
    let mut i = 14;
    for p in s.pr.iter_mut() {
        p.inc = k[i];
        p.local = k[i + 1];
        i += 2;
        for t in p.th.iter_mut() {
            let b = k[i];
            *t = Th {
                pc: PCS[(b & 31) as usize],
                tgt: b & 32 != 0,
                cont: b & 64 != 0,
                try_: b & 128 != 0,
                reg: k[i + 1],
            };
            i += 2;
        }
    }
    s
}

fn in_section(pc: Pc) -> bool {
    matches!(pc, Pc::Post1 | Pc::Post2 | Pc::C1 | Pc::C2 | Pc::C3 | Pc::C4 | Pc::Rel)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
struct Th {
    pc: Pc,
    /// the one live register: the word seen (SetWait), the word slept on
    /// (Sleep..Take), the DIRTY value read (Post2), or the base txn (C2, C3).
    /// Zero whenever dead, so that equal states compare equal.
    reg: u8,
    /// the alternate slot being written (C2, C3)
    tgt: bool,
    /// this acquire has slept: it takes the word with WAIT set
    cont: bool,
    /// this attempt is a trylock (may give up; takeover keeps WAIT as seen)
    try_: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
struct Pr {
    inc: u8,
    /// holder of the local mutex: 0 free, else thread + 1. Under the
    /// `two_inners` bug each thread has its own: bit t set = thread t holds its own.
    local: u8,
    th: [Th; MAXT],
}

#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
struct St {
    /// the lock word: id << 1 | WAIT; 0 free
    w: u8,
    dirty: u8,
    /// meta slots: (txn in the body, txn the checksum covers). Valid iff equal.
    slots: [(u8, u8); 2],
    /// FLD-2 `LOCK_EX` holder (pid slot + 1) and the `LOCK_SH` holders
    ex: u8,
    sh: u8,
    committed: u8,
    need_rec: bool,
    pr: [Pr; MAXP],
    /// reader: pc (0 pick, 1 validate), slot, txn read
    rd: (u8, u8, u8),
    faults: u8,
    execs: u8,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Word,
    Fld2,
}

#[derive(Clone, Copy, Default)]
struct Bugs {
    /// `owner_dead` answers "dead" for a live owner (reading Unknown as dead)
    unknown_is_dead: bool,
    /// one local mutex per mapping, not per file (the registry keyed by the
    /// sidecar, opened by two paths)
    two_inners: bool,
    /// WLOCK1 processes skip `flock(LOCK_SH)`
    no_shared_flock: bool,
    /// the boot reinit also clears the word
    reinit_clears_word: bool,
    /// the takeover stores instead of CASing from the exact word seen
    takeover_store: bool,
}

#[derive(Clone)]
struct Cfg {
    name: &'static str,
    kinds: Vec<Kind>,
    threads: usize,
    max_commits: u8,
    max_faults: u8,
    max_execs: u8,
    reinit: bool,
    reader: bool,
    /// writers also take the trylock paths (give up; takeover from a word seen held)
    tries: bool,
    /// per-thread progress may fail for WLOCK1 threads: the exec-collision
    /// residual (an exec'd image that matches its old identity and never writes)
    prog_residual: bool,
    bugs: Bugs,
    /// what this configuration must show: None = all checked properties hold;
    /// Some(p) = property p is violated (a bug injection)
    expect: Option<&'static str>,
}

#[derive(Clone, Copy)]
struct Lbl {
    fault: bool,
    commit: Option<(u8, u8)>,
}

fn id_of(p: usize, inc: u8) -> u8 {
    p as u8 * INC + inc + 1
}

impl St {
    fn alive(&self, id: u8) -> bool {
        let p = ((id - 1) / INC) as usize;
        self.pr[p].inc == (id - 1) % INC
    }
    fn newest(&self) -> (usize, u8) {
        let mut best: Option<(usize, u8)> = None;
        for (i, &(t, c)) in self.slots.iter().enumerate() {
            if t == c && best.is_none_or(|(_, b)| t > b) {
                best = Some((i, t));
            }
        }
        best.expect("no valid meta slot")
    }
}

struct Viol(&'static str, String);

fn successors(s: &St, cfg: &Cfg, out: &mut Vec<(St, Lbl)>) -> Result<(), Viol> {
    let np = cfg.kinds.len();
    let b = cfg.bugs;
    let normal = Lbl { fault: false, commit: None };
    for p in 0..np {
        let kind = cfg.kinds[p];
        let me = id_of(p, s.pr[p].inc);
        for t in 0..cfg.threads {
            let th = s.pr[p].th[t];
            let mut push = |f: &dyn Fn(&mut St)| {
                let mut n = s.clone();
                f(&mut n);
                out.push((n, normal));
            };
            let set = |n: &mut St, f: &dyn Fn(&mut Th)| f(&mut n.pr[p].th[t]);
            let local_free = |n: &St| {
                if b.two_inners {
                    n.pr[p].local & (1 << t) == 0
                } else {
                    n.pr[p].local == 0
                }
            };
            let take_local = |n: &mut St| {
                if b.two_inners {
                    n.pr[p].local |= 1 << t
                } else {
                    n.pr[p].local = t as u8 + 1
                }
            };
            let drop_local = |n: &mut St| {
                if b.two_inners {
                    n.pr[p].local &= !(1 << t)
                } else {
                    n.pr[p].local = 0
                }
            };
            match th.pc {
                Pc::Idle => {
                    if s.committed < cfg.max_commits {
                        for try_ in [false, cfg.tries] {
                            push(&|n| set(n, &|x| *x = Th { pc: Pc::Local, try_, ..Th::default() }));
                        }
                    }
                }
                Pc::Local => {
                    if local_free(s) {
                        push(&|n| {
                            take_local(n);
                            let next = if kind == Kind::Word { Pc::Sh } else { Pc::OldEx };
                            set(n, &|x| x.pc = next);
                        });
                    } else if th.try_ {
                        push(&|n| set(n, &|x| x.pc = Pc::Idle)); // EBUSY
                    }
                }
                Pc::Sh => {
                    if b.no_shared_flock || s.sh & (1 << p) != 0 {
                        push(&|n| set(n, &|x| x.pc = Pc::Load));
                    } else if s.ex == 0 {
                        push(&|n| {
                            n.sh |= 1 << p;
                            set(n, &|x| x.pc = Pc::Load);
                        });
                    } else if th.try_ {
                        push(&|n| set(n, &|x| x.pc = Pc::Unl));
                    }
                }
                Pc::OldEx => {
                    if s.ex == 0 && s.sh == 0 {
                        push(&|n| {
                            n.ex = p as u8 + 1;
                            set(n, &|x| x.pc = Pc::Post1);
                        });
                    } else if th.try_ {
                        push(&|n| set(n, &|x| x.pc = Pc::Unl));
                    }
                }
                Pc::Load => {
                    let w = s.w;
                    if w == 0 {
                        push(&|n| set(n, &|x| x.pc = Pc::CasFree));
                    } else if w >> 1 == me {
                        push(&|n| set(n, &|x| x.pc = Pc::Post1)); // stale self
                    } else if th.try_ {
                        // trylock: give up, or (the suspect aged) ask about the owner
                        push(&|n| set(n, &|x| x.pc = Pc::Unl));
                        push(&|n| {
                            set(n, &|x| {
                                x.reg = w;
                                x.pc = Pc::Live;
                            })
                        });
                    } else {
                        push(&|n| {
                            set(n, &|x| {
                                x.reg = w;
                                x.pc = Pc::SetWait;
                            })
                        });
                    }
                }
                Pc::CasFree => push(&|n| {
                    if n.w == 0 {
                        n.w = me << 1 | th.cont as u8;
                        set(n, &|x| x.pc = Pc::Post1);
                    } else {
                        set(n, &|x| x.pc = Pc::Load);
                    }
                }),
                Pc::SetWait => push(&|n| {
                    if n.w == th.reg {
                        n.w |= 1;
                        let held = n.w;
                        set(n, &|x| {
                            x.reg = held;
                            x.cont = true;
                            x.pc = Pc::Sleep;
                        });
                    } else {
                        set(n, &|x| {
                            x.pc = Pc::Load;
                            x.reg = 0;
                        });
                    }
                }),
                // a wake, a changed value, or the timeout: every sleep ends
                Pc::Sleep => push(&|n| set(n, &|x| x.pc = Pc::Check)),
                Pc::Check => push(&|n| {
                    let (next, reg) = if n.w == th.reg { (Pc::Live, th.reg) } else { (Pc::Load, 0) };
                    set(n, &|x| {
                        x.pc = next;
                        x.reg = reg;
                    });
                }),
                Pc::Live => {
                    let owner = th.reg >> 1;
                    let dead = !s.alive(owner);
                    // definite answer, or Unknown (always allowed: one-sided)
                    if dead || b.unknown_is_dead {
                        push(&|n| set(n, &|x| x.pc = Pc::Take));
                    }
                    if th.try_ {
                        push(&|n| {
                            set(n, &|x| {
                                x.pc = Pc::Unl;
                                x.reg = 0;
                            })
                        });
                    } else {
                        push(&|n| set(n, &|x| x.pc = Pc::Sleep));
                    }
                }
                Pc::Take => push(&|n| {
                    let next = if n.w == th.reg || b.takeover_store {
                        n.w = me << 1 | (th.reg & 1);
                        Pc::Post1
                    } else if th.try_ {
                        Pc::Unl
                    } else {
                        Pc::Load
                    };
                    set(n, &|x| {
                        x.pc = next;
                        x.reg = 0;
                    });
                }),
                Pc::Post1 => push(&|n| {
                    let d = n.dirty;
                    set(n, &|x| {
                        x.reg = d;
                        x.pc = Pc::Post2;
                    })
                }),
                Pc::Post2 => match th.reg {
                    0 => push(&|n| {
                        n.dirty = 1;
                        set(n, &|x| {
                            x.pc = Pc::C1;
                            x.reg = 0;
                        });
                    }),
                    1 => {
                        // recovery succeeds ...
                        push(&|n| {
                            n.dirty = 1;
                            n.need_rec = false;
                            set(n, &|x| {
                                x.pc = Pc::C1;
                                x.reg = 0;
                            });
                        });
                        // ... or fails: POISON, release, error
                        push(&|n| {
                            n.dirty = 2;
                            set(n, &|x| {
                                x.reg = 0;
                                x.pc = Pc::Rel;
                            });
                        });
                    }
                    _ => push(&|n| {
                        set(n, &|x| {
                            x.reg = 0;
                            x.pc = Pc::Rel;
                        })
                    }),
                },
                Pc::C1 => {
                    if s.need_rec && !cfg.reinit {
                        return Err(Viol("REC", format!("p{p}t{t} entered the section unrecovered")));
                    }
                    let (i, base) = s.newest();
                    push(&|n| {
                        set(n, &|x| {
                            x.reg = base;
                            x.tgt = i == 0;
                            x.pc = Pc::C2;
                        })
                    });
                    push(&|n| set(n, &|x| x.pc = Pc::C4)); // rollback
                }
                Pc::C2 => push(&|n| {
                    n.slots[th.tgt as usize].0 = th.reg + 1;
                    set(n, &|x| x.pc = Pc::C3);
                }),
                Pc::C3 => {
                    if th.reg != s.committed {
                        return Err(Viol(
                            "SEQ",
                            format!("p{p}t{t} publishes {} after {} commits", th.reg + 1, s.committed),
                        ));
                    }
                    if s.dirty == 2 {
                        return Err(Viol("POI", format!("p{p}t{t} publishes on a POISONed lock")));
                    }
                    let mut n = s.clone();
                    n.slots[th.tgt as usize].1 = th.reg + 1;
                    n.committed += 1;
                    n.pr[p].th[t] = Th { pc: Pc::C4, ..th };
                    n.pr[p].th[t].reg = 0;
                    n.pr[p].th[t].tgt = false;
                    out.push((n, Lbl { fault: false, commit: Some((p as u8, t as u8)) }));
                }
                Pc::C4 => push(&|n| {
                    if n.dirty == 1 {
                        n.dirty = 0;
                    }
                    set(n, &|x| x.pc = Pc::Rel);
                }),
                Pc::Rel => push(&|n| {
                    match kind {
                        Kind::Word => {
                            if n.w >> 1 == me {
                                n.w = 0;
                            }
                        }
                        Kind::Fld2 => n.ex = 0,
                    }
                    set(n, &|x| x.pc = Pc::Unl);
                }),
                Pc::Unl => push(&|n| {
                    drop_local(n);
                    set(n, &|x| *x = Th::default());
                }),
            }
        }
        // faults
        let died_in_section = |s: &St| (0..cfg.threads).any(|t| matches!(s.pr[p].th[t].pc, Pc::C1 | Pc::C2 | Pc::C3 | Pc::C4));
        if s.faults < cfg.max_faults && s.pr[p].inc + 1 < INC {
            // SIGKILL; the pid is reused at once by a new process (new start time)
            let mut n = s.clone();
            if died_in_section(s) && s.dirty == 1 {
                n.need_rec = true;
            }
            n.pr[p] = Pr { inc: s.pr[p].inc + 1, ..Pr::default() };
            n.sh &= !(1 << p);
            if n.ex == p as u8 + 1 {
                n.ex = 0;
            }
            n.faults += 1;
            out.push((n, Lbl { fault: true, commit: None }));
        }
        if s.execs < cfg.max_execs {
            // exec: same pid and start time, no threads, no fds (CLOEXEC), no mapping
            let mut n = s.clone();
            if died_in_section(s) && s.dirty == 1 {
                n.need_rec = true;
            }
            n.pr[p] = Pr { inc: s.pr[p].inc, ..Pr::default() };
            n.sh &= !(1 << p);
            if n.ex == p as u8 + 1 {
                n.ex = 0;
            }
            n.execs += 1;
            out.push((n, Lbl { fault: true, commit: None }));
        }
    }
    if cfg.reinit && s.faults < cfg.max_faults {
        // the boot reinit (post_attach) on a boot id that only looks changed
        let mut n = s.clone();
        n.dirty = 0;
        if cfg.bugs.reinit_clears_word {
            n.w = 0;
        }
        n.faults += 1;
        out.push((n, Lbl { fault: true, commit: None }));
    }
    if cfg.reader {
        let mut n = s.clone();
        match s.rd.0 {
            0 => {
                let (i, _) = s.newest();
                n.rd = (1, i as u8, s.slots[i].0);
            }
            _ => {
                let (_, sl, txn) = s.rd;
                if s.slots[sl as usize].1 == txn && txn > s.committed {
                    return Err(Viol("RD", format!("reader accepted txn {txn} with {} published", s.committed)));
                }
                n.rd = (0, 0, 0);
            }
        }
        out.push((n, normal));
    }
    Ok(())
}

fn check_state(s: &St, cfg: &Cfg) -> Result<(), Viol> {
    let mut inside = vec![];
    for p in 0..cfg.kinds.len() {
        for t in 0..cfg.threads {
            if in_section(s.pr[p].th[t].pc) {
                inside.push(format!("p{p}t{t}"));
            }
        }
    }
    if inside.len() > 1 {
        return Err(Viol("ME", format!("in the section together: {}", inside.join(", "))));
    }
    let (_, newest) = s.newest();
    if newest != s.committed {
        return Err(Viol("SEQ", format!("newest valid meta {newest} != {} publishes", s.committed)));
    }
    Ok(())
}

struct Outcome {
    states: usize,
    edges: usize,
    violation: Option<(&'static str, String, Vec<String>)>,
    prog_fail: usize,
    per_thread_fail: Vec<(String, usize)>,
    secs: f64,
}

fn initial(cfg: &Cfg) -> St {
    let mut s = St { slots: [(0, 0), (1, 0)], ..St::default() };
    for p in 0..cfg.kinds.len() {
        s.pr[p] = Pr::default();
    }
    s
}

fn trace(idx: usize, parent: &[u32], states: &[Key]) -> Vec<String> {
    let mut v = vec![];
    let mut i = idx;
    loop {
        let s = unpack(&states[i]);
        v.push(format!(
            "w={:#x} dirty={} slots={:?} ex={} sh={:#b} committed={} need_rec={} procs(inc,[pc]):{:?}",
            s.w,
            s.dirty,
            s.slots,
            s.ex,
            s.sh,
            s.committed,
            s.need_rec,
            s.pr.iter().map(|p| (p.inc, p.th.iter().map(|t| t.pc).collect::<Vec<_>>())).collect::<Vec<_>>()
        ));
        if i == 0 {
            break;
        }
        i = parent[i] as usize;
    }
    v.reverse();
    v
}

fn explore(cfg: &Cfg) -> Outcome {
    let t0 = Instant::now();
    let mut index: HashMap<Key, u32> = HashMap::new();
    let mut states: Vec<Key> = vec![];
    let mut parent: Vec<u32> = vec![];
    // the graph in CSR form, for the liveness pass. A target's top bit marks a
    // fault edge; `commit_by` holds p*MAXT+t+1 of a commit edge, else 0.
    let mut off: Vec<u32> = vec![0];
    let mut to: Vec<u32> = vec![];
    let mut commit_by: Vec<u8> = vec![];
    let k0 = pack(&initial(cfg));
    index.insert(k0, 0);
    states.push(k0);
    parent.push(0);
    let mut head = 0;
    let mut buf = vec![];
    let fail = |head: usize, p, m, parent: &[u32], states: &[Key], edges: usize| Outcome {
        states: states.len(),
        edges,
        violation: Some((p, m, trace(head, parent, states))),
        prog_fail: 0,
        per_thread_fail: vec![],
        secs: t0.elapsed().as_secs_f64(),
    };
    while head < states.len() {
        let s = unpack(&states[head]);
        if let Err(Viol(p, m)) = check_state(&s, cfg) {
            return fail(head, p, m, &parent, &states, to.len());
        }
        buf.clear();
        if let Err(Viol(p, m)) = successors(&s, cfg, &mut buf) {
            return fail(head, p, m, &parent, &states, to.len());
        }
        for (n, l) in buf.drain(..) {
            let k = pack(&n);
            let id = match index.get(&k) {
                Some(&i) => i,
                None => {
                    let i = states.len() as u32;
                    assert!(i < 40_000_000, "state space over the 40 M cap");
                    index.insert(k, i);
                    states.push(k);
                    parent.push(head as u32);
                    i
                }
            };
            to.push(id | (l.fault as u32) << 31);
            commit_by.push(l.commit.map_or(0, |(p, t)| p * MAXT as u8 + t + 1));
        }
        off.push(to.len() as u32);
        head += 1;
    }
    drop(index);
    let nedges = to.len();
    // liveness: backward closure over the normal (fault-free) edges
    let n = states.len();
    let mut rcount = vec![0u32; n + 1];
    for &j in &to {
        if j >> 31 == 0 {
            rcount[j as usize + 1] += 1;
        }
    }
    for i in 0..n {
        rcount[i + 1] += rcount[i];
    }
    let mut rfrom = vec![0u32; rcount[n] as usize];
    let mut fill = rcount.clone();
    for i in 0..n {
        for e in off[i] as usize..off[i + 1] as usize {
            let j = to[e];
            if j >> 31 == 0 {
                rfrom[fill[j as usize] as usize] = i as u32;
                fill[j as usize] += 1;
            }
        }
    }
    drop(fill);
    let committed = |i: usize| states[i][8];
    let dirty = |i: usize| states[i][1];
    let closure = |goal: &dyn Fn(usize) -> bool| -> Vec<bool> {
        let mut ok = vec![false; n];
        let mut stack = vec![];
        for (i, slot) in ok.iter_mut().enumerate() {
            if goal(i) {
                *slot = true;
                stack.push(i as u32);
            }
        }
        while let Some(j) = stack.pop() {
            for &i in &rfrom[rcount[j as usize] as usize..rcount[j as usize + 1] as usize] {
                if !ok[i as usize] {
                    ok[i as usize] = true;
                    stack.push(i);
                }
            }
        }
        ok
    };
    let done = |i: usize| committed(i) >= cfg.max_commits;
    let commits_here = |i: usize, who: u8| {
        (off[i] as usize..off[i + 1] as usize).any(|e| if who == 0 { commit_by[e] != 0 } else { commit_by[e] == who })
    };
    let ok = closure(&|i| done(i) || commits_here(i, 0));
    let prog_fail = (0..n).filter(|&i| !ok[i] && dirty(i) != 2).count();
    let mut per_thread_fail = vec![];
    for p in 0..cfg.kinds.len() {
        for t in 0..cfg.threads {
            let who = (p * MAXT + t + 1) as u8;
            // goal: t commits, or the work bound is reached with t idle (not
            // stuck in an acquire). `done` alone would hide a starved thread.
            let pc_at = 14 + p * (2 + 2 * MAXT) + 2 + 2 * t;
            let ok = closure(&|i| commits_here(i, who) || (done(i) && states[i][pc_at] & 31 == 0));
            let fails = (0..n).filter(|&i| !ok[i] && dirty(i) != 2).count();
            if let Some(first) = (0..n).find(|&i| !ok[i] && dirty(i) != 2) {
                if std::env::var_os("WLOCK1_MODEL_WHY").is_some() {
                    eprintln!("p{p}t{t}: first state that cannot reach its commit:");
                    for l in trace(first, &parent, &states) {
                        eprintln!("  {l}");
                    }
                }
            }
            per_thread_fail.push((format!("p{p}t{t}({:?})", cfg.kinds[p]), fails));
        }
    }
    Outcome {
        states: n,
        edges: nedges,
        violation: None,
        prog_fail,
        per_thread_fail,
        secs: t0.elapsed().as_secs_f64(),
    }
}

fn configs() -> Vec<Cfg> {
    use Kind::*;
    let base = Cfg {
        name: "",
        kinds: vec![],
        threads: 1,
        max_commits: 3,
        max_faults: 2,
        reinit: false,
        reader: true,
        tries: true,
        prog_residual: false,
        bugs: Bugs::default(),
        expect: None,
        max_execs: 0,
    };
    let bug = |name, kinds: Vec<Kind>, threads, bugs, expect, reinit| Cfg {
        name,
        kinds,
        threads,
        bugs,
        expect: Some(expect),
        reinit,
        ..base.clone()
    };
    vec![
        // the core: three WLOCK1 processes, every fault
        Cfg { name: "word-3p", kinds: vec![Word, Word, Word], max_commits: 2, reader: false, tries: false, ..base.clone() },
        // two processes, more faults and commits, the reader and the trylock paths
        Cfg { name: "word-2p", kinds: vec![Word, Word], max_faults: 3, ..base.clone() },
        // two threads per process: the local level and the stale-self rule
        Cfg { name: "word-2p-2threads", kinds: vec![Word, Word], threads: 2, max_commits: 2, reader: false, ..base.clone() },
        // an exec whose new idversion matches the old one in its low 14 bits
        // (an ordinary exec is a new identity: the crash transition)
        Cfg { name: "word-2p-exec-collision", kinds: vec![Word, Word], max_execs: 2, prog_residual: true, ..base.clone() },
        Cfg { name: "word-1p-2threads-exec-collision", kinds: vec![Word], threads: 2, max_execs: 2, max_faults: 1, prog_residual: true, ..base.clone() },
        // an FLD-2 build attached next to WLOCK1 builds
        Cfg { name: "mixed-2word-1fld2", kinds: vec![Word, Word, Fld2], max_commits: 2, reader: false, tries: false, ..base.clone() },
        Cfg { name: "mixed-1word-1fld2", kinds: vec![Word, Fld2], max_faults: 3, max_execs: 1, prog_residual: true, ..base.clone() },
        Cfg { name: "mixed-1word-1fld2-2threads", kinds: vec![Word, Fld2], threads: 2, max_commits: 2, reader: false, ..base.clone() },
        // today's protocol, as the baseline (FLD-2 exec drops the CLOEXEC fd)
        Cfg { name: "fld2-3p", kinds: vec![Fld2, Fld2, Fld2], max_execs: 1, ..base.clone() },
        // the spurious boot reinit (REC is not checked here, see the note in main)
        Cfg { name: "word-2p-reinit", kinds: vec![Word, Word], reinit: true, max_faults: 3, ..base.clone() },
        bug("BUG unknown-is-dead", vec![Word, Word], 1, Bugs { unknown_is_dead: true, ..Bugs::default() }, "ME", false),
        bug("BUG two-inners", vec![Word], 2, Bugs { two_inners: true, ..Bugs::default() }, "ME", false),
        bug("BUG no-shared-flock", vec![Word, Fld2], 1, Bugs { no_shared_flock: true, ..Bugs::default() }, "ME", false),
        bug("BUG reinit-clears-word", vec![Word, Word], 1, Bugs { reinit_clears_word: true, ..Bugs::default() }, "ME", true),
        bug("BUG takeover-store", vec![Word, Word, Word], 1, Bugs { takeover_store: true, ..Bugs::default() }, "ME", false),
    ]
}

fn main() {
    let only: Vec<String> = std::env::args().skip(1).collect();
    let mut bad = 0;
    for cfg in configs() {
        if !only.is_empty() && !only.iter().any(|o| cfg.name.contains(o.as_str())) {
            continue;
        }
        let o = explore(&cfg);
        let verdict = match &o.violation {
            None => "all safety properties hold".to_string(),
            Some((p, m, _)) => format!("VIOLATION {p}: {m}"),
        };
        println!(
            "== {}: kinds={:?} threads={} commits<={} faults<={} execs<={} reinit={} reader={}",
            cfg.name, cfg.kinds, cfg.threads, cfg.max_commits, cfg.max_faults, cfg.max_execs, cfg.reinit, cfg.reader
        );
        println!("   states={} edges={} secs={:.1}  {}", o.states, o.edges, o.secs, verdict);
        // REC is checked only where no spurious reinit runs: the reinit resets DIRTY
        // (an upstream residual, the same under FLD-2), so it would report that.
        let got = o.violation.as_ref().map(|v| v.0);
        let pass = match (cfg.expect, got) {
            (None, None) => {
                println!("   PROG: states that cannot reach a commit without a fault: {}", o.prog_fail);
                for (who, f) in &o.per_thread_fail {
                    println!("   PROG/{who}: states from which it cannot commit: {f}");
                }
                o.prog_fail == 0
                    && o.per_thread_fail
                        .iter()
                        .zip(cfg.kinds.iter().flat_map(|k| std::iter::repeat_n(*k, cfg.threads)))
                        .all(|((_, f), k)| *f == 0 || k == Kind::Fld2 || cfg.prog_residual)
            }
            (Some(want), Some(g)) => want == g,
            (None, Some(_)) => false,
            (Some(_), None) => false,
        };
        if let (Some(_), Some((_, _, tr))) = (cfg.expect, &o.violation) {
            println!("   counterexample ({} steps), last 6:", tr.len());
            for l in tr.iter().rev().take(6).rev() {
                println!("     {l}");
            }
        } else if let Some((_, _, tr)) = &o.violation {
            for l in tr {
                println!("     {l}");
            }
        }
        println!("   expected {} -> {}", cfg.expect.map_or("pass".to_string(), |e| format!("violation {e}")), if pass { "OK" } else { "UNEXPECTED" });
        if !pass {
            bad += 1;
        }
    }
    std::process::exit(if bad == 0 { 0 } else { 1 });
}
