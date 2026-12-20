//! WLOCK2: an explicit-state model checker for mpedb's writer lock on macOS
//! with the advisory queue of patch 0007.
//!
//! It is WLOCK1's checker (wlock1/model) with the queue added: every
//! interleaving of N processes, each a 0007 build (`Q`), a 0006 build (`W6`)
//! or an FLD-2 build (`Fld2`), and the faults: SIGKILL at any step (the pid is
//! reused at once), exec with a colliding idversion, SIGSTOP of a process that
//! does not own the lock, the spurious boot reinit. docs/WLOCK2.md §5 has the
//! table from the Rust to these steps.
//!
//! Safety, in every state or on every transition (as WLOCK1):
//!   ME, SEQ, RD, REC, POI
//! New:
//!   OWN   a 0007 or 0006 process that is only waiting is never the owner the
//!         word names (so a dead or stopped waiter owns nothing);
//!   BYP   once a waiter has asked, and has looked and found the lock held,
//!         others get the lock at most `bypass` times before it does. With
//!         k slots the bound is k (see `sleepy` in `configs`).
//! Over the graph without fault transitions:
//!   PROG, PROG/t as WLOCK1; a stopped process's own threads are exempt.
//!   With `timeouts: false` a sleep ends only by a wake, so PROG then says
//!   that no wake-up is ever lost (reported as LOST).
//!
//!   wlock2-model [--large] [name ...]      CAP=<states> (about 200 bytes each)

use std::time::Instant;

const MAXP: usize = 3;
const MAXT: usize = 2;
const MAXK: usize = 3;
const INC: u8 = 4;
const BYP_CAP: u8 = 14;

macro_rules! pcs { ($($v:ident),* $(,)?) => {
    #[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
    enum Pc { #[default] $($v),* }
    const PCS: &[Pc] = &[$(Pc::$v),*];
} }
pcs! {
    Idle, Local, Sh,
    // 0006: load, CAS, WAIT, sleep, check, owner_dead, takeover (as wlock1/model)
    Load, CasFree, SetWait, Sleep, Check, Live, Take,
    OldEx,
    // 0007, trylock: load, CAS
    TLoad, TCas,
    // 0007, acquire. Look: load the word. Res: load `reserved`. Cas: 0 -> me.
    Look, Res, Cas,
    // claim a slot (CAS of its id), then its bit
    Claim, Bit,
    // the queued loop: read seq, ask, (Look), set WAIT, go to sleep, asleep
    Seen, Ask, Wait, SleepIn, Asleep,
    // after a timed-out sleep: owner_dead, the takeover CAS
    Dead, Over,
    // `taken`: reservation and cursor; own bits; own slot; the look at `asked`
    Tk1, Tk2, Tk3, Tk4,
    // took a free lock that is reserved for another by now: give it back, poke
    Back, BackB, BackW,
    // the section (common): post_acquire, commit, writer_unlock
    Post1, Post2, C1, C2, C3, C4, Sec,
    Rel,
    // 0007, release with WAIT set: pick an asker, purge its slot if dead; pick
    // a sleeper, purge; the CAS to 0; after it: look at `claimed`, bump, wake
    RAsk, RAskP, RSlp, RSlpP, RFree, RScan, RBump, RWake,
    Unl,
}

fn in_section(pc: Pc) -> bool {
    use Pc::*;
    matches!(pc, Back | Tk1 | Tk2 | Tk3 | Tk4 | Post1 | Post2 | C1 | C2 | C3 | C4 | Sec | Rel | RAsk | RAskP | RSlp | RSlpP | RFree)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct Th {
    pc: Pc,
    /// the word seen, the DIRTY value or the base txn; zero when dead
    reg: u8,
    /// 0007: its slot + 1, or 0
    slot: u8,
    /// release: the slot being handled + 1, or 0
    at: u8,
    /// release: the claimed bits not yet poked
    rest: u8,
    /// bypass ghost: 0 not counting, else count + 1
    byp: u8,
    tgt: bool,
    try_: bool,
    /// 0006: has slept. 0007: has queued. It takes the word with WAIT.
    cont: bool,
    /// 0007: has woken up once: it asks, and spins
    awake: bool,
    /// 0007: its slot's seq changed since it read it
    sig: bool,
    /// 0007: the reservation it found is overdue. Release: handling an asker.
    flag: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct Pr {
    inc: u8,
    local: u8,
    stopped: bool,
    th: [Th; MAXT],
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
struct St {
    w: u8, // id << 1 | WAIT
    dirty: u8,
    meta: [(u8, u8); 2],
    ex: u8,
    sh: u8,
    committed: u8,
    need_rec: bool,
    rd: (u8, u8, u8),
    faults: u8,
    execs: u8,
    // the queue
    id: [u8; MAXK],
    claimed: u8,
    asked: u8,
    reserved: u8,
    cursor: u8,
    pr: [Pr; MAXP],
}

const PB: usize = 1 + 6 * MAXT;
const KEY: usize = 12 + MAXK + 2 + MAXP * PB;
type Key = [u8; KEY];

fn pack(s: &St) -> Key {
    let mut k = [0u8; KEY];
    let g = [
        s.w,
        s.dirty | (s.need_rec as u8) << 2 | s.ex << 4,
        s.meta[0].0, s.meta[0].1, s.meta[1].0, s.meta[1].1,
        s.sh, s.committed, s.rd.0 | s.rd.1 << 1, s.rd.2,
        s.faults, s.execs,
    ];
    k[..12].copy_from_slice(&g);
    k[12..12 + MAXK].copy_from_slice(&s.id);
    k[12 + MAXK] = s.claimed | s.asked << 4;
    k[13 + MAXK] = s.reserved | s.cursor << 4;
    let mut i = 14 + MAXK;
    for p in &s.pr {
        k[i] = p.inc | p.local << 3 | (p.stopped as u8) << 7;
        for (j, t) in p.th.iter().enumerate() {
            let b = &mut k[i + 1 + 6 * j..i + 7 + 6 * j];
            b[0] = t.pc as u8;
            b[1] = t.reg;
            b[2] = t.slot | t.at << 4;
            b[3] = t.rest;
            b[4] = t.byp;
            b[5] = t.tgt as u8 | (t.try_ as u8) << 1 | (t.cont as u8) << 2 | (t.awake as u8) << 3
                | (t.sig as u8) << 4 | (t.flag as u8) << 5;
        }
        i += PB;
    }
    k
}

fn unpack(k: &Key) -> St {
    let mut s = St {
        w: k[0],
        dirty: k[1] & 3,
        need_rec: k[1] & 4 != 0,
        ex: k[1] >> 4,
        meta: [(k[2], k[3]), (k[4], k[5])],
        sh: k[6],
        committed: k[7],
        rd: (k[8] & 1, k[8] >> 1, k[9]),
        faults: k[10],
        execs: k[11],
        claimed: k[12 + MAXK] & 15,
        asked: k[12 + MAXK] >> 4,
        reserved: k[13 + MAXK] & 15,
        cursor: k[13 + MAXK] >> 4,
        ..St::default()
    };
    s.id.copy_from_slice(&k[12..12 + MAXK]);
    let mut i = 14 + MAXK;
    for p in s.pr.iter_mut() {
        p.inc = k[i] & 7;
        p.local = k[i] >> 3 & 15;
        p.stopped = k[i] & 128 != 0;
        for (j, t) in p.th.iter_mut().enumerate() {
            let b = &k[i + 1 + 6 * j..i + 7 + 6 * j];
            *t = Th {
                pc: PCS[b[0] as usize],
                reg: b[1],
                slot: b[2] & 15,
                at: b[2] >> 4,
                rest: b[3],
                byp: b[4],
                tgt: b[5] & 1 != 0,
                try_: b[5] & 2 != 0,
                cont: b[5] & 4 != 0,
                awake: b[5] & 8 != 0,
                sig: b[5] & 16 != 0,
                flag: b[5] & 32 != 0,
            };
        }
        i += PB;
    }
    s
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind { Q, W6, Fld2 }

#[derive(Clone, Copy, Default)]
struct Bugs {
    // WLOCK1's five
    unknown_is_dead: bool,
    two_inners: bool,
    no_shared_flock: bool,
    reinit_clears_word: bool,
    takeover_store: bool,
    // the queue's
    /// a release with an asker writes the asker's identity into the word
    handoff: bool,
    /// a reservation never runs out
    no_patience: bool,
    /// the release does not look at `claimed` again after it freed the word
    no_recheck: bool,
    /// a poke wakes without changing the seq
    poke_no_bump: bool,
    /// an acquirer does not look at `asked`
    owner_blind: bool,
    /// an acquirer does not look at the reservation again once it owns the word
    no_give_back: bool,
    /// nobody holds back for a reservation
    ignore_reserved: bool,
    /// `image_gone` may say gone for a live waiter
    purge_live: bool,
    /// the scan starts at slot 0 every time
    no_cursor: bool,
}

#[derive(Clone)]
struct Cfg {
    name: &'static str,
    kinds: Vec<Kind>,
    threads: usize,
    /// slots in the queue
    k: usize,
    /// 0: no bound. The section is then one step, and the state space is
    /// finite because nothing counts commits.
    max_commits: u8,
    max_faults: u8,
    max_execs: u8,
    /// SIGSTOP is among the faults
    stops: bool,
    /// SIGKILL is among the faults
    kills: bool,
    reinit: bool,
    reader: bool,
    tries: bool,
    /// a sleep may time out
    timeouts: bool,
    /// a reservation may run out
    patience: bool,
    /// BYP: the bound, checked when set
    bypass: Option<u8>,
    /// per-thread progress may fail (the exec collision; W6 and Fld2 next to Q)
    prog_residual: bool,
    bugs: Bugs,
    expect: Option<&'static str>,
    large: bool,
}

#[derive(Clone, Copy)]
struct Lbl {
    fault: bool,
    /// this transition is (p, t)'s progress: a publish, or its section
    commit: Option<(u8, u8)>,
}

fn id_of(p: usize, inc: u8) -> u8 {
    p as u8 * INC + inc + 1
}

fn next(bits: u8, from: u8, k: usize) -> Option<usize> {
    (0..k).map(|d| (from as usize + d) % k).find(|i| bits & (1 << i) != 0)
}

impl St {
    fn alive(&self, id: u8) -> bool {
        id != 0 && self.pr[((id - 1) / INC) as usize].inc == (id - 1) % INC
    }
    fn newest(&self) -> (usize, u8) {
        let mut best: Option<(usize, u8)> = None;
        for (i, &(t, c)) in self.meta.iter().enumerate() {
            if t == c && best.is_none_or(|(_, b)| t > b) {
                best = Some((i, t));
            }
        }
        best.expect("no valid meta slot")
    }
    /// `seq[i]` changes: whoever claims slot i and has read it will notice.
    fn bump(&mut self, i: usize) {
        for p in self.pr.iter_mut() {
            for t in p.th.iter_mut() {
                if t.slot == i as u8 + 1 {
                    t.sig = true;
                }
            }
        }
    }
    /// `__ulock_wake` on slot i: true if somebody slept there.
    fn wake(&mut self, i: usize) -> bool {
        for p in self.pr.iter_mut() {
            for t in p.th.iter_mut() {
                if t.slot == i as u8 + 1 && t.pc == Pc::Asleep {
                    t.pc = Pc::Seen;
                    t.reg = 0;
                    t.awake = true;
                    return true;
                }
            }
        }
        false
    }
}

struct Viol(&'static str, String);

fn successors(s: &St, cfg: &Cfg, out: &mut Vec<(St, Lbl)>) -> Result<(), Viol> {
    use Pc::*;
    let np = cfg.kinds.len();
    let b = cfg.bugs;
    let normal = Lbl { fault: false, commit: None };
    let whole = cfg.max_commits != 0; // the section is modelled step by step
    for p in 0..np {
        if s.pr[p].stopped {
            continue;
        }
        let kind = cfg.kinds[p];
        let me = id_of(p, s.pr[p].inc);
        for t in 0..cfg.threads {
            let th = s.pr[p].th[t];
            let mut push = |f: &dyn Fn(&mut St, &mut Th)| {
                let mut n = s.clone();
                let mut x = n.pr[p].th[t];
                f(&mut n, &mut x);
                // this step gets the lock, to keep: the others are passed by it
                let owns = |pc| in_section(pc) && pc != Back;
                if owns(x.pc) && !owns(th.pc) {
                    x.byp = 0;
                    for (q, pr) in n.pr.iter_mut().enumerate() {
                        for (u, o) in pr.th.iter_mut().enumerate() {
                            if (q, u) != (p, t) && o.byp != 0 && o.byp < BYP_CAP {
                                o.byp += 1;
                            }
                        }
                    }
                }
                n.pr[p].th[t] = x;
                out.push((n, normal));
            };
            let local_free = if b.two_inners { s.pr[p].local & (1 << t) == 0 } else { s.pr[p].local == 0 };
            let slot_bit = |x: &Th| 1u8 << (x.slot - 1);
            match th.pc {
                Idle => {
                    if !whole || s.committed < cfg.max_commits {
                        for try_ in [false, true] {
                            if !try_ || cfg.tries {
                                push(&|_, x| *x = Th { pc: Local, try_, ..Th::default() });
                            }
                        }
                    }
                }
                Local => {
                    if local_free {
                        push(&|n, x| {
                            if b.two_inners { n.pr[p].local |= 1 << t } else { n.pr[p].local = t as u8 + 1 }
                            x.pc = if kind == Kind::Fld2 { OldEx } else { Sh };
                        });
                    } else if th.try_ {
                        push(&|_, x| x.pc = Idle);
                    }
                }
                Sh => {
                    let on = match (kind, th.try_) {
                        (Kind::Q, true) => TLoad,
                        (Kind::Q, false) => Look,
                        _ => Load,
                    };
                    if b.no_shared_flock || s.sh & (1 << p) != 0 {
                        push(&|_, x| x.pc = on);
                    } else if s.ex == 0 {
                        push(&|n, x| {
                            n.sh |= 1 << p;
                            x.pc = on;
                        });
                    } else if th.try_ {
                        push(&|_, x| x.pc = Unl);
                    }
                }
                OldEx => {
                    if s.ex == 0 && s.sh == 0 {
                        push(&|n, x| {
                            n.ex = p as u8 + 1;
                            x.pc = Post1;
                        });
                    } else if th.try_ {
                        push(&|_, x| x.pc = Unl);
                    }
                }

                // ---------------------------------------- 0006 (wlock1/model)
                Load => {
                    let w = s.w;
                    if w == 0 {
                        push(&|_, x| x.pc = CasFree);
                    } else if w >> 1 == me {
                        push(&|_, x| x.pc = Post1);
                    } else if th.try_ {
                        push(&|_, x| x.pc = Unl);
                        push(&|_, x| (x.reg, x.pc) = (w, Live));
                    } else {
                        push(&|_, x| (x.reg, x.pc) = (w, SetWait));
                    }
                }
                CasFree => push(&|n, x| {
                    if n.w == 0 {
                        n.w = me << 1 | x.cont as u8;
                        x.pc = Post1;
                    } else {
                        x.pc = Load;
                    }
                }),
                SetWait => push(&|n, x| {
                    if n.w == x.reg {
                        n.w |= 1;
                        (x.reg, x.cont, x.pc) = (n.w, true, Sleep);
                    } else {
                        (x.reg, x.pc) = (0, Load);
                    }
                }),
                Sleep => push(&|_, x| x.pc = Check),
                Check => push(&|n, x| (x.reg, x.pc) = if n.w == x.reg { (x.reg, Live) } else { (0, Load) }),
                Live => {
                    if !s.alive(th.reg >> 1) || b.unknown_is_dead {
                        push(&|_, x| x.pc = Take);
                    }
                    if th.try_ {
                        push(&|_, x| (x.reg, x.pc) = (0, Unl));
                    } else {
                        push(&|_, x| x.pc = Sleep);
                    }
                }
                Take => push(&|n, x| {
                    if n.w == x.reg || b.takeover_store {
                        n.w = me << 1 | (x.reg & 1);
                        x.pc = if kind == Kind::Q { Tk1 } else { Post1 };
                    } else {
                        x.pc = if x.try_ { Unl } else { Load };
                    }
                    x.reg = 0;
                }),

                // --------------------------------------------- 0007, trylock
                TLoad => {
                    let w = s.w;
                    if w == 0 {
                        push(&|_, x| x.pc = TCas);
                    } else if w >> 1 == me {
                        push(&|_, x| x.pc = Tk1);
                    } else {
                        push(&|_, x| x.pc = Unl);
                        push(&|_, x| (x.reg, x.pc) = (w, Live));
                    }
                }
                TCas => push(&|n, x| {
                    if n.w == 0 {
                        n.w = me << 1;
                        x.pc = Tk1;
                    } else {
                        x.pc = Unl;
                    }
                }),

                // --------------------------------------------- 0007, acquire
                Look => {
                    let w = s.w;
                    if w >> 1 == me {
                        push(&|_, x| (x.pc, x.flag) = (Tk1, false));
                    } else if w == 0 {
                        push(&|_, x| x.pc = Res);
                    } else if !th.cont {
                        push(&|_, x| x.pc = Claim); // out of spins
                    } else {
                        push(&|_, x| {
                            (x.reg, x.pc) = (w, Wait);
                            // asked, and has looked: from here on it counts
                            if x.awake && x.slot != 0 && x.byp == 0 && cfg.bypass.is_some() {
                                x.byp = 1;
                            }
                        });
                    }
                }
                Res => {
                    let r = s.reserved;
                    if r == 0 || r == th.slot || b.ignore_reserved {
                        push(&|_, x| (x.pc, x.flag) = (Cas, false));
                    } else {
                        // hold back ...
                        push(&|_, x| x.pc = Look);
                        // ... until it is overdue
                        if cfg.patience && !b.no_patience {
                            push(&|_, x| (x.pc, x.flag) = (Cas, true));
                        }
                    }
                }
                Cas => push(&|n, x| {
                    if n.w == 0 {
                        n.w = me << 1 | (x.cont || x.flag) as u8;
                        let r = n.reserved;
                        let late = r != 0 && r != x.slot && !x.flag;
                        x.pc = if late && !b.no_give_back && !b.ignore_reserved { Back } else { Tk1 };
                        if x.pc == Back {
                            x.at = r;
                        }
                    } else {
                        (x.pc, x.flag) = (Look, false);
                    }
                }),
                Back => push(&|n, x| {
                    n.w = 0;
                    x.pc = BackB;
                }),
                BackB => push(&|n, x| {
                    n.bump(x.at as usize - 1);
                    x.pc = BackW;
                }),
                BackW => push(&|n, x| {
                    n.wake(x.at as usize - 1);
                    (x.at, x.pc) = (0, Look);
                }),
                Claim => {
                    let at = |d: usize| (p + d) % cfg.k;
                    let free = (0..cfg.k).map(at).find(|&i| s.id[i] == 0 || s.id[i] == me);
                    let left = (0..cfg.k).map(at).find(|&i| s.claimed & (1 << i) == 0 && s.id[i] != 0 && !s.alive(s.id[i]));
                    match free.or(left) {
                        Some(i) => push(&|n, x| {
                            n.id[i] = me;
                            (x.slot, x.cont, x.pc) = (i as u8 + 1, true, Bit);
                        }),
                        None => push(&|_, x| (x.cont, x.pc) = (true, Look)),
                    }
                }
                Bit => push(&|n, x| {
                    n.claimed |= slot_bit(x);
                    x.pc = Seen;
                }),
                Seen => push(&|_, x| {
                    x.sig = false;
                    x.pc = if x.awake { Ask } else { Look };
                }),
                Ask => push(&|n, x| {
                    n.asked |= slot_bit(x);
                    x.pc = Look;
                }),
                Wait => {
                    push(&|n, x| {
                        if n.w == x.reg {
                            n.w |= 1;
                            (x.reg, x.pc) = (n.w, SleepIn);
                        } else {
                            (x.reg, x.pc) = (0, if x.slot != 0 { Seen } else { Claim });
                        }
                    });
                    // spinning: look again
                    if th.awake && s.w == th.reg && th.reg & 1 != 0 {
                        push(&|_, x| (x.reg, x.pc) = (0, if x.slot != 0 { Seen } else { Claim }));
                    }
                }
                SleepIn => push(&|_, x| {
                    if x.slot == 0 {
                        // on the word: every sleep ends (as 0006's)
                        x.awake = true;
                        x.pc = Dead;
                    } else if x.sig {
                        x.awake = true;
                        (x.reg, x.pc) = (0, Seen);
                    } else {
                        x.pc = Asleep;
                    }
                }),
                Asleep => {
                    if cfg.timeouts {
                        push(&|_, x| (x.awake, x.pc) = (true, Dead));
                    }
                }
                // the word is as it was: owner_dead? Else, or if not: go round
                Dead => {
                    let again = if th.slot != 0 { Seen } else { Claim };
                    if s.w == th.reg && (!s.alive(th.reg >> 1) || b.unknown_is_dead) {
                        push(&|_, x| x.pc = Over);
                    }
                    push(&|_, x| (x.reg, x.pc) = (0, again));
                }
                Over => push(&|n, x| {
                    if n.w == x.reg || b.takeover_store {
                        n.w = me << 1 | 1;
                        (x.pc, x.flag) = (Tk1, false);
                    } else {
                        x.pc = if x.slot != 0 { Seen } else { Claim };
                    }
                    x.reg = 0;
                }),
                Tk1 => push(&|n, x| {
                    let r = n.reserved;
                    if r != 0 {
                        n.reserved = 0;
                        if x.flag {
                            n.asked &= !(1 << (r - 1));
                        }
                        if x.flag || x.slot == r {
                            n.cursor = r % cfg.k as u8;
                        }
                    } else if x.slot != 0 && n.asked & !slot_bit(x) == 0 {
                        n.cursor = x.slot % cfg.k as u8;
                    }
                    x.flag = false;
                    x.pc = if x.slot != 0 { Tk2 } else { Tk4 };
                }),
                Tk2 => push(&|n, x| {
                    n.asked &= !slot_bit(x);
                    n.claimed &= !slot_bit(x);
                    x.pc = Tk3;
                }),
                Tk3 => push(&|n, x| {
                    n.id[x.slot as usize - 1] = 0;
                    x.slot = 0;
                    x.pc = Tk4;
                }),
                Tk4 => push(&|n, x| {
                    if n.asked != 0 && !b.owner_blind {
                        n.w |= 1;
                    }
                    (x.cont, x.awake, x.sig) = (false, false, false);
                    x.pc = if whole { Post1 } else { Sec };
                }),

                // ---------------------------------------------- the section
                Sec => {
                    push(&|_, x| x.pc = Rel);
                    out.last_mut().unwrap().1.commit = Some((p as u8, t as u8));
                }
                Post1 => {
                    if !whole {
                        push(&|_, x| x.pc = Sec);
                    } else {
                        push(&|n, x| (x.reg, x.pc) = (n.dirty, Post2));
                    }
                }
                Post2 => match th.reg {
                    0 => push(&|n, x| {
                        n.dirty = 1;
                        (x.reg, x.pc) = (0, C1);
                    }),
                    1 => {
                        push(&|n, x| {
                            n.dirty = 1;
                            n.need_rec = false;
                            (x.reg, x.pc) = (0, C1);
                        });
                        push(&|n, x| {
                            n.dirty = 2;
                            (x.reg, x.pc) = (0, Rel);
                        });
                    }
                    _ => push(&|_, x| (x.reg, x.pc) = (0, Rel)),
                },
                C1 => {
                    if s.need_rec && !cfg.reinit {
                        return Err(Viol("REC", format!("p{p}t{t} entered the section unrecovered")));
                    }
                    let (i, base) = s.newest();
                    push(&|_, x| (x.reg, x.tgt, x.pc) = (base, i == 0, C2));
                    push(&|_, x| x.pc = C4);
                }
                C2 => push(&|n, x| {
                    n.meta[x.tgt as usize].0 = x.reg + 1;
                    x.pc = C3;
                }),
                C3 => {
                    if th.reg != s.committed {
                        return Err(Viol("SEQ", format!("p{p}t{t} publishes {} after {} commits", th.reg + 1, s.committed)));
                    }
                    if s.dirty == 2 {
                        return Err(Viol("POI", format!("p{p}t{t} publishes on a POISONed lock")));
                    }
                    push(&|n, x| {
                        n.meta[x.tgt as usize].1 = x.reg + 1;
                        n.committed += 1;
                        (x.reg, x.tgt, x.pc) = (0, false, C4);
                    });
                    out.last_mut().unwrap().1.commit = Some((p as u8, t as u8));
                }
                C4 => push(&|n, x| {
                    if n.dirty == 1 {
                        n.dirty = 0;
                    }
                    x.pc = Rel;
                }),

                // ---------------------------------------------- the release
                Rel => push(&|n, x| {
                    x.pc = Unl;
                    match kind {
                        Kind::Fld2 => n.ex = 0,
                        Kind::W6 => {
                            if n.w >> 1 == me {
                                n.w = 0;
                            }
                        }
                        Kind::Q => {
                            if n.w == me << 1 {
                                n.w = 0;
                            } else if n.w >> 1 == me {
                                x.pc = RAsk;
                            }
                        }
                    }
                }),
                RAsk | RSlp => {
                    let asking = th.pc == RAsk;
                    let from = if b.no_cursor { 0 } else { s.cursor };
                    let pick = next(if asking { s.asked } else { s.claimed }, from, cfg.k);
                    let Some(i) = pick else {
                        push(&|n, x| {
                            if asking {
                                n.reserved = 0;
                                x.pc = RSlp;
                            } else {
                                (x.at, x.flag, x.pc) = (0, false, RFree);
                            }
                        });
                        continue;
                    };
                    let gone = s.id[i] == 0 || s.id[i] == me || !s.alive(s.id[i]);
                    if !gone {
                        push(&|n, x| {
                            if asking {
                                n.reserved = i as u8 + 1;
                            }
                            (x.at, x.flag, x.pc) = (i as u8 + 1, asking, RFree);
                        });
                    }
                    if gone || b.purge_live {
                        push(&|n, x| {
                            n.asked &= !(1 << i);
                            n.claimed &= !(1 << i);
                            (x.reg, x.at, x.pc) = (n.id[i], i as u8 + 1, if asking { RAskP } else { RSlpP });
                        });
                    }
                }
                RAskP | RSlpP => push(&|n, x| {
                    let i = x.at as usize - 1;
                    if n.id[i] == x.reg {
                        n.id[i] = 0;
                    }
                    (x.reg, x.at) = (0, 0);
                    x.pc = if x.pc == RAskP { RAsk } else { RSlp };
                }),
                RFree => push(&|n, x| {
                    if n.w >> 1 == me {
                        n.w = if b.handoff && x.flag { n.id[x.at as usize - 1] << 1 | 1 } else { 0 };
                        x.pc = if x.flag { RBump } else { RScan };
                    } else {
                        (x.at, x.flag, x.pc) = (0, false, Unl);
                    }
                }),
                RScan => push(&|n, x| {
                    x.rest = if b.no_recheck { 0 } else { n.claimed };
                    if x.at == 0 {
                        x.at = next(x.rest, n.cursor, cfg.k).map_or(0, |i| i as u8 + 1);
                    }
                    x.pc = if x.at == 0 { Unl } else { RBump };
                    if x.at == 0 {
                        x.rest = 0;
                    }
                }),
                RBump => push(&|n, x| {
                    if !b.poke_no_bump {
                        n.bump(x.at as usize - 1);
                        // `n` still holds this thread's old copy; it has no slot
                    }
                    x.pc = RWake;
                }),
                RWake => push(&|n, x| {
                    let i = x.at - 1;
                    let woke = n.wake(i as usize);
                    x.rest &= !(1 << i);
                    let more = if woke || x.flag { None } else { next(x.rest, i, cfg.k) };
                    match more {
                        Some(j) => (x.at, x.pc) = (j as u8 + 1, RBump),
                        None => (x.at, x.rest, x.flag, x.pc) = (0, 0, false, Unl),
                    }
                }),
                Unl => push(&|n, x| {
                    if b.two_inners { n.pr[p].local &= !(1 << t) } else { n.pr[p].local = 0 }
                    *x = Th::default();
                }),
            }
        }
        // ---------------------------------------------------------- faults
        let died_in_section = (0..cfg.threads).any(|t| matches!(s.pr[p].th[t].pc, C1 | C2 | C3 | C4)) && s.dirty == 1;
        let gone = |inc: u8| {
            let mut n = s.clone();
            n.need_rec |= died_in_section;
            n.pr[p] = Pr { inc, ..Pr::default() };
            n.sh &= !(1 << p);
            if n.ex == p as u8 + 1 {
                n.ex = 0;
            }
            n
        };
        let fault = Lbl { fault: true, commit: None };
        if s.faults < cfg.max_faults {
            if cfg.kills && s.pr[p].inc + 1 < INC {
                let mut n = gone(s.pr[p].inc + 1);
                n.faults += 1;
                out.push((n, fault));
            }
            // SIGSTOP, for good, of a process that does not own the lock
            if cfg.stops && s.w >> 1 != me && s.ex != p as u8 + 1 {
                let mut n = s.clone();
                n.pr[p].stopped = true;
                n.faults += 1;
                out.push((n, fault));
            }
        }
        if s.execs < cfg.max_execs {
            let mut n = gone(s.pr[p].inc);
            n.execs += 1;
            out.push((n, fault));
        }
    }
    if cfg.reinit && s.faults < cfg.max_faults {
        let mut n = s.clone();
        n.dirty = 0;
        if b.reinit_clears_word {
            n.w = 0;
        }
        n.faults += 1;
        out.push((n, Lbl { fault: true, commit: None }));
    }
    if cfg.reader {
        let mut n = s.clone();
        if s.rd.0 == 0 {
            let (i, _) = s.newest();
            n.rd = (1, i as u8, s.meta[i].0);
        } else {
            let (_, sl, txn) = s.rd;
            if s.meta[sl as usize].1 == txn && txn > s.committed {
                return Err(Viol("RD", format!("reader accepted txn {txn} with {} published", s.committed)));
            }
            n.rd = (0, 0, 0);
        }
        out.push((n, normal));
    }
    Ok(())
}

fn check_state(s: &St, cfg: &Cfg) -> Result<(), Viol> {
    let mut inside = vec![];
    for p in 0..cfg.kinds.len() {
        for t in 0..cfg.threads {
            let th = s.pr[p].th[t];
            if in_section(th.pc) {
                inside.push(format!("p{p}t{t}"));
            }
            if let Some(max) = cfg.bypass {
                if th.byp > max + 1 {
                    return Err(Viol("BYP", format!("p{p}t{t} has asked, and others got the lock more than {max} times first")));
                }
            }
        }
        // a colliding exec leaves the word with the new image: not a waiter's
        let idle = (0..cfg.threads).all(|t| !in_section(s.pr[p].th[t].pc));
        if cfg.max_execs == 0 && cfg.kinds[p] != Kind::Fld2 && idle && s.w >> 1 == id_of(p, s.pr[p].inc) {
            return Err(Viol("OWN", format!("the word names p{p}, which is not in the section")));
        }
    }
    if inside.len() > 1 {
        return Err(Viol("ME", format!("in the section together: {}", inside.join(", "))));
    }
    if s.newest().1 != s.committed {
        return Err(Viol("SEQ", format!("newest valid meta {} != {} publishes", s.newest().1, s.committed)));
    }
    Ok(())
}

struct Outcome {
    states: usize,
    edges: usize,
    violation: Option<(&'static str, String, Vec<String>)>,
    max_byp: u8,
    secs: f64,
}

fn show(s: &St, cfg: &Cfg) -> String {
    let procs: Vec<String> = (0..cfg.kinds.len())
        .map(|p| {
            let t: Vec<String> = s.pr[p].th[..cfg.threads]
                .iter()
                .map(|t| format!("{:?}{}{}", t.pc, if t.slot != 0 { format!("@{}", t.slot - 1) } else { String::new() }, if t.awake { "!" } else { "" }))
                .collect();
            format!("p{p}.{}{}[{}]", s.pr[p].inc, if s.pr[p].stopped { " STOPPED" } else { "" }, t.join(" "))
        })
        .collect();
    let w = if s.w == 0 { "free".into() } else { format!("p{}.{}{}", ((s.w >> 1) - 1) / INC, ((s.w >> 1) - 1) % INC, if s.w & 1 != 0 { "+WAIT" } else { "" }) };
    format!(
        "word={w} dirty={} commits={} claimed={:#b} asked={:#b} reserved={} cursor={} ids={:?} | {}",
        s.dirty, s.committed, s.claimed, s.asked, s.reserved, s.cursor, &s.id[..cfg.k], procs.join(" ")
    )
}

/// The visited set: an open-addressed table of indices into `states`, so each
/// state is stored once.
struct Seen {
    tab: Vec<u32>,
    mask: usize,
}
fn hash(k: &Key) -> usize {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for c in k.chunks(8) {
        let mut b = [0u8; 8];
        b[..c.len()].copy_from_slice(c);
        h = (h ^ u64::from_le_bytes(b)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        h ^= h >> 29;
    }
    h as usize
}
impl Seen {
    fn find(&self, k: &Key, states: &[Key]) -> Result<u32, usize> {
        let mut i = hash(k) & self.mask;
        loop {
            match self.tab[i] {
                0 => return Err(i),
                j if states[j as usize - 1] == *k => return Ok(j - 1),
                _ => i = (i + 1) & self.mask,
            }
        }
    }
    fn grow(&mut self, states: &[Key]) {
        let n = (self.mask + 1) * 2;
        self.tab = vec![0; n];
        self.mask = n - 1;
        for (j, k) in states.iter().enumerate() {
            let mut i = hash(k) & self.mask;
            while self.tab[i] != 0 {
                i = (i + 1) & self.mask;
            }
            self.tab[i] = j as u32 + 1;
        }
    }
}

fn explore(cfg: &Cfg, cap: usize) -> Outcome {
    let t0 = Instant::now();
    let mut seen = Seen { tab: vec![0; 1 << 16], mask: (1 << 16) - 1 };
    let mut states: Vec<Key> = vec![];
    let mut parent: Vec<u32> = vec![];
    let mut off: Vec<u32> = vec![0];
    let mut to: Vec<u32> = vec![];
    let mut commit_by: Vec<u8> = vec![];
    let mut max_byp = 0;
    let trace = |idx: usize, parent: &[u32], states: &[Key]| {
        let mut v = vec![];
        let mut i = idx;
        loop {
            v.push(show(&unpack(&states[i]), cfg));
            if i == 0 {
                break;
            }
            i = parent[i] as usize;
        }
        v.reverse();
        v
    };
    let k0 = pack(&St { meta: [(0, 0), (1, 0)], ..St::default() });
    assert_eq!(pack(&unpack(&k0)), k0);
    let at = seen.find(&k0, &states).unwrap_err();
    seen.tab[at] = 1;
    states.push(k0);
    parent.push(0);
    let mut head = 0;
    let mut buf = vec![];
    while head < states.len() {
        let s = unpack(&states[head]);
        let mut bad = check_state(&s, cfg).err();
        max_byp = s.pr.iter().flat_map(|p| p.th.iter()).map(|t| t.byp.saturating_sub(1)).fold(max_byp, u8::max);
        buf.clear();
        if bad.is_none() {
            bad = successors(&s, cfg, &mut buf).err();
        }
        if let Some(Viol(p, m)) = bad {
            let tr = trace(head, &parent, &states);
            return Outcome { states: states.len(), edges: to.len(), violation: Some((p, m, tr)), max_byp, secs: t0.elapsed().as_secs_f64() };
        }
        for (n, l) in buf.drain(..) {
            let k = pack(&n);
            debug_assert!(unpack(&k) == n);
            let id = match seen.find(&k, &states) {
                Ok(i) => i,
                Err(at) => {
                    let i = states.len();
                    if i >= cap {
                        let m = format!("state space over the cap of {cap}: nothing concluded");
                        return Outcome { states: i, edges: to.len(), violation: Some(("CAP", m, vec![])), max_byp, secs: t0.elapsed().as_secs_f64() };
                    }
                    seen.tab[at] = i as u32 + 1;
                    states.push(k);
                    parent.push(head as u32);
                    if states.len() * 10 > (seen.mask + 1) * 7 {
                        seen.grow(&states);
                    }
                    i as u32
                }
            };
            to.push(id | (l.fault as u32) << 31);
            commit_by.push(l.commit.map_or(0, |(p, t)| p * MAXT as u8 + t + 1));
        }
        off.push(u32::try_from(to.len()).expect("over 4 G edges"));
        head += 1;
    }
    drop(seen);
    // liveness: backward closure over the fault-free edges
    let n = states.len();
    let mut rcount = vec![0u32; n + 1];
    for &j in to.iter().filter(|&&j| j >> 31 == 0) {
        rcount[j as usize + 1] += 1;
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
    let closure = |goal: &dyn Fn(usize) -> bool| -> Vec<bool> {
        let mut ok: Vec<bool> = (0..n).map(goal).collect();
        let mut stack: Vec<u32> = (0..n).filter(|&i| ok[i]).map(|i| i as u32).collect();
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
    let name = if cfg.timeouts { "PROG" } else { "LOST" };
    let whole = cfg.max_commits != 0;
    let poisoned = |i: usize| states[i][1] & 3 == 2;
    let done = |i: usize| whole && states[i][7] >= cfg.max_commits;
    let goes = |i: usize, who: u8| {
        (off[i] as usize..off[i + 1] as usize).any(|e| if who == 0 { commit_by[e] != 0 } else { commit_by[e] == who })
    };
    let mut violation = None;
    let running = |i: usize| unpack(&states[i]).pr[..cfg.kinds.len()].iter().any(|p| !p.stopped);
    let ok = closure(&|i| done(i) || goes(i, 0));
    if let Some(i) = (0..n).find(|&i| !ok[i] && !poisoned(i) && running(i)) {
        let m = format!("no commit is reachable from {} states", (0..n).filter(|&i| !ok[i] && !poisoned(i) && running(i)).count());
        violation = Some((name, m, trace(i, &parent, &states)));
    }
    for p in 0..cfg.kinds.len() {
        for t in 0..cfg.threads {
            let who = (p * MAXT + t + 1) as u8;
            let ok = closure(&|i| goes(i, who) || (done(i) && unpack(&states[i]).pr[p].th[t].pc == Pc::Idle));
            let stuck = |i: usize| !ok[i] && !poisoned(i) && !unpack(&states[i]).pr[p].stopped;
            let fails = (0..n).filter(|&i| stuck(i)).count();
            if fails > 0 {
                println!("   {name}/p{p}t{t}({:?}): cannot go on from {fails} states", cfg.kinds[p]);
                if violation.is_none() && !cfg.prog_residual {
                    let i = (0..n).find(|&i| stuck(i)).unwrap();
                    violation = Some((name, format!("p{p}t{t} cannot get the lock again"), trace(i, &parent, &states)));
                }
            }
        }
    }
    Outcome { states: n, edges: to.len(), violation, max_byp, secs: t0.elapsed().as_secs_f64() }
}

fn configs() -> Vec<Cfg> {
    use Kind::*;
    // bounded commits, the whole section, faults, timeouts
    let base = Cfg {
        name: "", kinds: vec![], threads: 1, k: 2, max_commits: 2, max_faults: 1, max_execs: 0,
        stops: false, kills: true, reinit: false, reader: false, tries: false, timeouts: true, patience: true,
        bypass: None, prog_residual: false, bugs: Bugs::default(), expect: None, large: false,
    };
    // endless loops, the section in one step
    let open = Cfg { max_commits: 0, max_faults: 0, kills: false, ..base.clone() };
    let bug = |c: &Cfg, name, bugs, expect| Cfg { name, bugs, expect: Some(expect), ..c.clone() };
    let order = Cfg { kinds: vec![Q, Q, Q], k: 3, timeouts: false, patience: false, bypass: Some(2), ..open.clone() };
    // One more than with wakes only: a release that has looked for askers does not
    // see one that asks just after, so one lock can go to anyone. Then the order
    // holds: 1 + (slots - 1).
    let sleepy = Cfg { timeouts: true, bypass: Some(3), ..order.clone() };
    let pair = Cfg { kinds: vec![Q, Q], ..base.clone() };
    let mixed_old = Cfg { kinds: vec![Q, Fld2], prog_residual: true, ..base.clone() };
    let stop = Cfg { kinds: vec![Q, Q, Q], k: 3, stops: true, max_faults: 1, ..open.clone() };
    vec![
        // the whole section: commit, DIRTY, recovery, reader, trylock
        Cfg { name: "q-2p", kinds: vec![Q, Q], reader: true, ..base.clone() },
        Cfg { name: "q-2p-try", kinds: vec![Q, Q], tries: true, ..base.clone() },
        Cfg { name: "q-2p-2threads", kinds: vec![Q, Q], threads: 2, max_commits: 1, max_faults: 1, ..base.clone() },
        Cfg { name: "q-2p-exec-collision", kinds: vec![Q, Q], max_execs: 1, prog_residual: true, ..base.clone() },
        Cfg { name: "q-2p-reinit", kinds: vec![Q, Q], reinit: true, max_faults: 2, ..base.clone() },
        // one slot for two waiters: one of them waits on the word
        Cfg { name: "q-3p-one-slot", kinds: vec![Q, Q, Q], k: 1, kills: true, max_faults: 1, ..open.clone() },
        // next to a 0006 build, and an FLD-2 build
        Cfg { name: "q+0006", kinds: vec![Q, W6], max_commits: 3, max_faults: 2, tries: true, ..base.clone() },
        Cfg { name: "2q+0006", kinds: vec![Q, Q, W6], kills: true, max_faults: 1, ..open.clone() },
        Cfg { name: "q+fld2", max_faults: 2, ..mixed_old.clone() },
        // endless loops
        Cfg { name: "lost-2p", kinds: vec![Q, Q], timeouts: false, patience: false, bypass: Some(1), ..open.clone() },
        Cfg { name: "lost-3p", ..order.clone() },
        // sleeps time out: more than one waiter asks at once, and at any moment
        Cfg { name: "order-3p", ..sleepy.clone() },
        Cfg { name: "stop-2p", kinds: vec![Q, Q], stops: true, kills: true, max_faults: 2, ..open.clone() },
        Cfg { name: "stop-3p", ..stop.clone() },
        // the large ones (--large)
        // over 40 and over 110 million states
        Cfg { name: "large-kill-3p-2slots", k: 2, stops: false, kills: true, large: true, ..stop.clone() },
        Cfg { name: "large-kill-3p", stops: false, kills: true, large: true, ..stop.clone() },
        Cfg { name: "large-2p", kinds: vec![Q, Q], max_commits: 3, max_faults: 2, reader: true, tries: true, large: true, ..base.clone() },
        Cfg { name: "large-order-3p-kill", kills: true, max_faults: 2, timeouts: true, bypass: None, large: true, ..order.clone() },
        Cfg { name: "large-3p-commits", kinds: vec![Q, Q, Q], k: 3, max_commits: 1, max_faults: 1, large: true, ..base.clone() },
        Cfg { name: "large-3p-kill-stop-2", kinds: vec![Q, Q, Q], k: 3, stops: true, kills: true, max_faults: 2, large: true, ..open.clone() },
        Cfg { name: "large-2p-2threads", kinds: vec![Q, Q], threads: 2, max_commits: 2, max_faults: 2, tries: true, large: true, ..base.clone() },
        Cfg { name: "large-2q+0006", kinds: vec![Q, Q, W6], max_commits: 2, max_faults: 1, large: true, ..base.clone() },
        // WLOCK1's mistakes, put back
        bug(&pair, "BUG unknown-is-dead", Bugs { unknown_is_dead: true, ..Bugs::default() }, "ME"),
        bug(&Cfg { kinds: vec![Q], threads: 2, ..base.clone() }, "BUG two-inners", Bugs { two_inners: true, ..Bugs::default() }, "ME"),
        bug(&mixed_old, "BUG no-shared-flock", Bugs { no_shared_flock: true, ..Bugs::default() }, "ME"),
        bug(&Cfg { reinit: true, ..pair.clone() }, "BUG reinit-clears-word", Bugs { reinit_clears_word: true, ..Bugs::default() }, "ME"),
        bug(&Cfg { kinds: vec![Q, Q, Q], kills: true, max_faults: 1, ..open.clone() }, "BUG takeover-store", Bugs { takeover_store: true, ..Bugs::default() }, "ME"),
        // the queue's own
        bug(&stop, "BUG handoff", Bugs { handoff: true, ..Bugs::default() }, "OWN"),
        bug(&stop, "BUG no-patience", Bugs { no_patience: true, ..Bugs::default() }, "PROG"),
        bug(&order, "BUG no-recheck", Bugs { no_recheck: true, ..Bugs::default() }, "LOST"),
        bug(&order, "BUG poke-no-bump", Bugs { poke_no_bump: true, ..Bugs::default() }, "LOST"),
        bug(&Cfg { bypass: None, ..order.clone() }, "BUG purge-live", Bugs { purge_live: true, ..Bugs::default() }, "LOST"),
        bug(&order, "BUG owner-blind", Bugs { owner_blind: true, ..Bugs::default() }, "BYP"),
        bug(&order, "BUG no-give-back", Bugs { no_give_back: true, ..Bugs::default() }, "BYP"),
        bug(&order, "BUG ignore-reserved", Bugs { ignore_reserved: true, ..Bugs::default() }, "BYP"),
        bug(&sleepy, "BUG no-cursor", Bugs { no_cursor: true, ..Bugs::default() }, "BYP"),
    ]
}

fn main() {
    let mut only: Vec<String> = std::env::args().skip(1).collect();
    let large = only.iter().any(|a| a == "--large");
    only.retain(|a| a != "--large");
    let cap: usize = std::env::var("CAP").ok().and_then(|v| v.parse().ok()).unwrap_or(if large { 100_000_000 } else { 40_000_000 });
    let mut bad = 0;
    for cfg in configs() {
        if only.is_empty() && cfg.large != large || !only.is_empty() && !only.iter().any(|o| cfg.name.contains(o.as_str())) {
            continue;
        }
        println!(
            "== {}: kinds={:?} threads={} slots={} commits<={} faults<={} (kill={} stop={}) execs<={} reinit={} reader={} try={} timeouts={} patience={}",
            cfg.name, cfg.kinds, cfg.threads, cfg.k, if cfg.max_commits == 0 { "endless".into() } else { cfg.max_commits.to_string() },
            cfg.max_faults, cfg.kills, cfg.stops, cfg.max_execs, cfg.reinit, cfg.reader, cfg.tries, cfg.timeouts, cfg.patience
        );
        let o = explore(&cfg, cap);
        let got = o.violation.as_ref().map(|v| v.0);
        let pass = got == cfg.expect;
        println!(
            "   states={} edges={} secs={:.1} {}{}",
            o.states, o.edges, o.secs,
            match &o.violation { None => "all properties hold".to_string(), Some((p, m, _)) => format!("VIOLATION {p}: {m}") },
            if cfg.bypass.is_some() && got.is_none() { format!("; most times others got the lock after an ask: {}", o.max_byp) } else { String::new() }
        );
        if let Some((_, _, tr)) = &o.violation {
            let full = !pass || std::env::var_os("WHY").is_some();
            println!("   trace of {} states{}", tr.len(), if full { ":" } else { ", the last 3:" });
            for l in tr.iter().skip(if full { 0 } else { tr.len().saturating_sub(3) }) {
                println!("     {l}");
            }
        }
        println!("   expected {} -> {}", cfg.expect.map_or("pass".into(), |e| format!("violation {e}")), if pass { "OK" } else { "UNEXPECTED" });
        bad += !pass as i32;
    }
    std::process::exit((bad != 0) as i32);
}
