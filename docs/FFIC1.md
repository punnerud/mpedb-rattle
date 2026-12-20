# FFIC1: composing proofs across the Rust/Rattle boundary

Date: 2026-12-20. mpedb at `70543d176049` (`MPEDB_COMMIT`); the RFIX1/WLOCK1 patches don't touch
`mpedb-types`, so the kernel here is the same with or without them. The native Rattle is the fork's
`rel2/rc3` `rattle-aarch64-macos` (sha256 `5b3a72f7…`), with its library at
`/Volumes/StorSSD/rattle/rattle` (`cb2ebf0f7`, library unchanged since `f2418174f`). Everything is
native on an Apple Silicon Mac: no container, no Rosetta. The code and the proofs are in
[`ffic1/`](../ffic1). Every number below is copied from output kept under `scratch/ffic1/` (ignored).

Upstream Rattle's README lists this open question:

> **Proving FFI**: Calls to C take their declared contract as an axiom, and no theorem covers the
> resulting executable. Is there a way we can easily compose theorems across languages?

FFIC1 tries one answer on one real kernel and measures it. The boundary contract is written once,
in Rattle. Rattle proves its side assuming that contract. A Rust verifier proves that the Rust side
meets it, and two rRETL lenses prove that the values cross without loss.

## Summary

- **Kernel:** mpedb's order-preserving key encoding (`mpedb-types/src/keycode.rs`) for the
  fixed-width key parts: NULL, INT, TIMESTAMP, DATE, TIME and BOOL (§1). The work goes in **both
  directions (Option C)**:
  - A: Rattle calls mpedb's own unmodified `encode_value`.
  - B: Rust calls a proved Rattle decoder.
  - C: one Rattle export encodes through Rust and decodes in Rattle.
- **Contract once:** the import's `requires`/`ensures` in `ffic1/rattle/kc/src/lib.rt` are
  Rattle's axiom. `ffic1/gen/obligations.py` turns that same text into the Rust side's proof
  obligation: one Kani harness per import, and one contract stub per export. The translation of
  clauses (311 lines of Python) and the Rust mirror of the five spec functions (103 lines) are
  trusted. The mirror is checked against AnTT on 553 vectors, which AnTT has to accept as `refl`
  lemmas (§2).
- **Rust verifier:** Kani 0.68.0 (CBMC), installed natively under `scratch/tools` (§2.3). Its
  proofs are bit-precise and complete inside stated bounds (keys up to 10 bytes, buffers up to 16
  bytes, loops unrolled 13 times, with unwinding assertions on). Its logic is far from AnTT's: a
  propositional encoding of bit-vectors, with no shared terms.
- **Proved:**
  - **Rattle side,** in AnTT by `rattle-prove --prove-only` on aarch64-macos, with core from the
    cache. `kc_decode` and `kc_roundtrip` meet their contracts, with the import's contract as
    hypothesis. Check time 17 s (`prove.sh`, fresh work folder, core cached).
  - **Rust side,** in Kani: 21 harnesses, all `SUCCESSFUL`, 427 s of wall time in all (233 s of it in CBMC) (§3). They
    show:
    - mpedb's encoder meets the import's contract for every key part;
    - the decoder that `kc_decode`'s contract describes *is* mpedb's `decode_value`, for every key
      of up to 10 bytes, at every start position and column type;
    - Rust's callers meet `kc_roundtrip`'s `requires`;
    - mpedb's own round trip and its memcmp order property hold for these parts.
- **Two lenses, in AnTT,** inside the Rattle crate (`lemmas/`), over the same definitions as the
  contracts, so nothing is translated (§4):
  - **L1, layout,** for each `repr(C)` struct that crosses. It is generated from both declarations
    and proves lossless and putback; rustc checks Rust's offsets.
  - **L2, key bytes:** S1 = (part, column type), S2 = bytes, R = column type. It proves the round
    trip, the PutGet law, self-delimitation, and that R is needed.
- **Tested:** the combined program, built by `rattle-build`, runs five differential checks against
  mpedb's original Rust. That is 119.5 M cases, every key of up to 3 bytes among them, with 0
  mismatches in 56.5 s (§6).
- **Faults:** eight planted faults (§7), all caught, but not all by a proof:
  - AnTT catches four (the field swap, the lost half in a declaration, the mistranslated spec, the
    decoder's off-by-one).
  - Kani catches three that AnTT accepts (the wrong contract, mpedb's off-by-one, the caller that
    breaks `requires`), and also the lost half.
  - **One, a lost half in glue code (F3), passes every proof.** Only the differential test catches it.
- **What can't be done today:**
  - No single theorem covers the executable. The join of the Rattle theorem, the Kani proofs and
    the lenses is a paper argument, with a trusted base listed item by item (§5).
  - On aarch64-macos there is no verdict at all: the compiled code is the baseline backend's, which
    is tested, not proved.
  - A verdict with foreign axioms exists only for x86_64-linux. It refuses `extern "C" fn` exports,
    so direction B can't get one on any target (§5.3).

## 1. The kernel and the direction

**Candidates.** The task offered the key encoding and the WAL decoder. STUDY.md ranks the WAL
record codec (`shm.rs:726-950`) first and the key encoding (target 4a) later, because it plans
ports by risk and speed. FFIC1 takes the key encoding, for reasons that are about the boundary:

- **It is pure and small,** with a crisp specification. `encode_value` writes a tag byte and a
  big-endian, sign-flipped i64, or a bool byte. `decode_value` reverses it, refusing truncated or
  corrupt keys without panicking.
- **It has a lens with a non-trivial residual.** A key does not carry its column type: NULL is one
  byte in every column, and INT, TIMESTAMP, DATE and TIME share one encoding. So R is the column
  type, not Unit, which is the case rRETL's laws are about.
- **STUDY.md already asks for these laws.** Target 4a's contract is the memcmp order
  (keycode.rs:1-10), "prefix-freeness for composite keys and `decode ∘ encode = id`". These are
  the order harness, L2's self-delimiting law and L2's round trip.
- **The WAL codec would bring more first.** Its records end in an xxh3 checksum keyed by the
  file offset (`wal_checksum`, `shm.rs:726`), and its page images borrow from the read buffer
  (`WalPageImg<'a>`). So the first composition would also need a hash on both sides and a borrowed
  result across the boundary. Those are worth doing, but second. They also make the WAL codec's R
  the offset, which is a good next lens.

The kernel is restricted to the fixed-width parts:

- **kind/ty 0 NULL,** word 0.
- **1 INT, 2 TIMESTAMP, 3 DATE, 4 TIME:** word is the i64's bits. The encoding is the byte 1, then
  `(word + 2^63) mod 2^64` big-endian.
- **5 BOOL:** word 0 or 1, encoded as the byte 1, then that byte.

TEXT, BLOB, FLOAT and NUMERIC are out. Their encoders have loops, escapes and allocations, and they
add proof cost without changing the composition.

**Direction: Option C, both.**

| | who calls whom | Rattle side | Rust side |
|---|---|---|---|
| A | Rattle → Rust | import `mpedb_kc_encode` with a contract (the axiom) | `ffic1/rust/shim.rs`: `#[no_mangle] extern "C"` over mpedb's `encode_value`, unmodified |
| B | Rust → Rattle | export `kc_decode`, proved | callers in `shim.rs` (`decode_value_via`) and `prog/` |
| C | both | export `kc_roundtrip`: encode through A, decode in Rattle | caller has to meet its `requires` |

A is the case upstream's README asks about: a foreign function's contract taken as an axiom. B is
the mirror image: a proved Rattle function that foreign code calls, whose contract the caller
relies on and whose `requires` the caller must meet. C makes both obligations meet in one call.

## 2. The contract, written once, and the Rust verifier

### 2.1 One text

The vocabulary is `ffic1/rattle/kc/specs/Lib.antt`, 38 lines without comments: `flip`, `valid`,
`fits`, `enc`, `dec`, and the record `Decoded`. The boundary contract is the import's clauses in
`ffic1/rattle/kc/src/lib.rt`:

```rattle
unsafe extern "C" {
    #[total]
    safe fn mpedb_kc_encode(part: KeyPart, out: &mut [u8]) -> usize
        requires { (specs.valid part.kind part.word ≡ true) × (9 ≤ length out.old) }
        ensures {
            (result ≡ length (specs.enc part.kind part.word))
            × (take result out.new ≡ specs.enc part.kind part.word)
            × (length out.new ≡ length out.old)
        };
}
```

The exports' clauses are written the same way:

- `kc_decode`: no `requires`. Its `ensures` says the result equals `specs.dec ty key` field by
  field.
- `kc_roundtrip`: `requires { specs.fits ty part.kind part.word ≡ true }`, and its `ensures` gives
  back the length of the encoding and the part.

### 2.2 From the text to the Rust obligation

`ffic1/gen/obligations.py` (311 lines without blank or comment lines) reads `lib.rt` and parses each clause. It
knows the five spec functions, `length` and `take`. It then writes `ffic1/kani/src/obligations.rs`,
which is generated, 38 lines of code, and kept in the repo so that a diff shows it.

**For each import, a harness.** It does the following:

1. Makes every argument symbolic. A `&mut [u8]` becomes a symbolic buffer of up to 16 bytes.
2. Assumes the `requires`.
3. Calls the Rust function through its C signature, with a slice passed as pointer and length.
4. Asserts the `ensures`, with `out.old` and `out.new` taken before and after the call.
5. Asserts the frame that Rattle's `&mut [u8]` implies: no byte past the slice changes.

**For each export, a contract stub,** `NAME_contract`, which is assume-guarantee seen from Rust:

1. Asserts the `requires`. This is the Rust caller's obligation.
2. Returns an arbitrary result on which it assumes the `ensures`. This is what the caller may rely
   on.

So a Rust property proved against the stub holds for any implementation that keeps the contract,
which Rattle proves the real one does.

A spec call that the clauses repeat is bound once with a `let`. Kani then evaluates
`specs.dec ty key` once, not three times.

**What is trusted here, and how it is checked.**

- **The clause translation** (`obligations.py`). It handles one small grammar: `×`, `≡`, `≤`, `<`,
  application, fields, `.old`/`.new`/`.now`, and literals. It fails on anything else rather than
  guess. Fault F4 (§7) shows it carrying a changed `ensures` through to Kani.
- **The mirror** (`ffic1/rust/spec.rs`, 103 lines without comments). It has one Rust function per
  AnTT definition, on `u128`, so no arithmetic overflows: no value reaches 2^65. Three
  identities keep Kani's formulas small. Each is exact on the values that reach it: `x % 2^64` is
  `x & (2^64-1)`, `n*256 + b` is `(n << 8) | b`, and `n / 2^k % 256` is the low byte of `n >> k`.
- **How the mirror is checked against AnTT.** `ffic1/gen/vectors.sh` runs the mirror on 553
  inputs and writes each answer as a lemma proved by `refl` (`lemmas/Vectors.antt`, generated). The
  inputs are 14 boundary words × 6 kinds through `enc` (84), each of those keys with a byte
  appended at the five column types through `dec` (420), and 7 malformed keys at the type numbers
  0 to 6 (49). AnTT checks them in the crate's proof, so a mirror that disagrees
  with the spec on any of them fails the Rattle proof (fault F5). This tests the mirror; it is not a
  proof of it.

### 2.3 Why Kani

| verifier | native on Apple Silicon | proves | over unmodified mpedb code | logic |
|---|---|---|---|---|
| **Kani 0.68.0** (chosen) | yes: `cargo install kani-verifier`, then an aarch64-apple-darwin bundle | bounded (complete inside the bound, with unwinding assertions) | yes, any Rust crate | CBMC: bit-vectors to SAT |
| Verus | yes (z3 binary) | full, SMT | no: code has to be written in `verus!` | SMT, first order |
| Creusot | needs opam, Why3 and solvers | full | needs annotations in the crate | Why3 |
| Aeneas + Charon | needs an OCaml build | full, in Lean | yes, through LLBC; mpedb's `Vec`/`String` use needs models | Lean 4: the closest to AnTT |

Only Kani was installed and run. The other rows come from each tool's documented requirements, not
from trying them.

Kani won on two counts:

- **It runs on mpedb's own `encode_value` and `decode_value`, unmodified.** A proof of a rewritten
  copy would only move the trust.
- **The kernel's domain is finite.** It is a `u32`, a `u64` and at most 9 bytes, so a bounded
  model checker covers all of it.

The price is the logic gap. Kani's answer is "no assertion fails on any input up to the bound", in
a bit-vector semantics of Rust's MIR. AnTT's is a term in type theory over ℕ. Nothing mechanical
connects them; §5 says what joins them instead.

Aeneas would turn the Rust into Lean, which is closer to AnTT. But the result would still be a
second logic beside AnTT, and the join would still be on paper.

**Installed** (user-level, all under `/Volumes/StorSSD/mpedb-rattle/scratch/tools`, by
`ffic1/kani/setup.sh`):

- `cargo/`, 49 MB: kani-verifier 0.68.0 and a rustup binary, self-updated to 1.29.4. The user's
  own rustup in `~/.cargo/bin` stays at 1.29.3.
- `kani/`, 352 MB: the Kani 0.68.0 bundle, which includes CBMC.
- `rustup/`, 1.3 GB: the toolchain nightly-2026-08-21-aarch64-apple-darwin.

`~/.cargo`, `~/.rustup` and the system are untouched.

## 3. The Rust side, proved

`ffic1/kani/run.sh` runs each harness alone (`cargo-kani -Z stubbing --output-format terse
--harness H --exact`) under `nice -n 10`, one CBMC at a time. Output, verbatim (`scratch/ffic1/kani-run.txt`):

```
obligations::obligation_mpedb_kc_encode: exit 0, 4 s wall; 0 of 3621 failed (349 unreachable); Verification Time: 2.474241s
props::kc_decode_contract_is_mpedb_decode_value::int: exit 0, 19 s wall; 0 of 1345 failed (76 unreachable); Verification Time: 12.266506s
props::kc_decode_contract_is_mpedb_decode_value::timestamp: exit 0, 20 s wall; 0 of 1345 failed (76 unreachable); Verification Time: 11.747968s
props::kc_decode_contract_is_mpedb_decode_value::date: exit 0, 20 s wall; 0 of 1345 failed (76 unreachable); Verification Time: 11.255802s
props::kc_decode_contract_is_mpedb_decode_value::time: exit 0, 20 s wall; 0 of 1345 failed (76 unreachable); Verification Time: 10.944465s
props::kc_decode_contract_is_mpedb_decode_value::boolean: exit 0, 19 s wall; 0 of 1344 failed (83 unreachable); Verification Time: 10.892893s
props::rust_caller_meets_kc_roundtrip_requires::int: exit 0, 14 s wall; 0 of 1734 failed (93 unreachable); Verification Time: 2.7923174s
props::rust_caller_meets_kc_roundtrip_requires::timestamp: exit 0, 11 s wall; 0 of 1734 failed (93 unreachable); Verification Time: 2.75228s
props::rust_caller_meets_kc_roundtrip_requires::date: exit 0, 11 s wall; 0 of 1734 failed (93 unreachable); Verification Time: 3.8173835s
props::rust_caller_meets_kc_roundtrip_requires::time: exit 0, 11 s wall; 0 of 1734 failed (93 unreachable); Verification Time: 2.6820621s
props::rust_caller_meets_kc_roundtrip_requires::boolean: exit 0, 11 s wall; 0 of 1734 failed (108 unreachable); Verification Time: 1.7721698s
props::mpedb_encode_then_decode_is_identity::int: exit 0, 41 s wall; 0 of 2327 failed (140 unreachable); Verification Time: 33.386566s
props::mpedb_encode_then_decode_is_identity::timestamp: exit 0, 55 s wall; 0 of 2327 failed (140 unreachable); Verification Time: 47.251778s
props::mpedb_encode_then_decode_is_identity::date: exit 0, 28 s wall; 0 of 2327 failed (140 unreachable); Verification Time: 17.849285s
props::mpedb_encode_then_decode_is_identity::time: exit 0, 30 s wall; 0 of 2327 failed (140 unreachable); Verification Time: 17.511889s
props::mpedb_encode_then_decode_is_identity::boolean: exit 0, 30 s wall; 0 of 2327 failed (149 unreachable); Verification Time: 18.590313s
props::mpedb_encode_preserves_order::int: exit 0, 16 s wall; 0 of 1950 failed (94 unreachable); Verification Time: 5.464801s
props::mpedb_encode_preserves_order::timestamp: exit 0, 19 s wall; 0 of 1950 failed (94 unreachable); Verification Time: 5.058898s
props::mpedb_encode_preserves_order::date: exit 0, 15 s wall; 0 of 1950 failed (94 unreachable); Verification Time: 4.270491s
props::mpedb_encode_preserves_order::time: exit 0, 18 s wall; 0 of 1950 failed (94 unreachable); Verification Time: 5.1174073s
props::mpedb_encode_preserves_order::boolean: exit 0, 15 s wall; 0 of 1950 failed (100 unreachable); Verification Time: 4.616123s
```

What each harness proves (props in `ffic1/kani/src/props.rs`, 121 lines without comments, hand-written):

| harness | statement | inputs |
|---|---|---|
| `obligation_mpedb_kc_encode` (generated) | the import's contract, from its own text: mpedb's encoder via the shim writes `specs.enc`, returns its length, and leaves the rest of the buffer alone | every `KeyPart` (all u32 × u64), every buffer content and length ≤ 16 |
| `kc_decode_contract_is_mpedb_decode_value::*` | any function meeting `kc_decode`'s contract, used as a `decode_value`, gives mpedb's `decode_value`: the same value or the same refusal, the same new position | every key ≤ 10 bytes, every start position, per column type |
| `rust_caller_meets_kc_roundtrip_requires::*` | Rust's caller meets the export's `requires` (the stub asserts it), and the result is mpedb's encoding length and the part | every value of the column |
| `mpedb_encode_then_decode_is_identity::*` | mpedb's own round trip, with any byte after the key | every value of the column |
| `mpedb_encode_preserves_order::*` | `memcmp` of keys = SQL order with NULLS FIRST | every pair of values of the column |

`*` is `int`, `timestamp`, `date`, `time` and `boolean`: one harness per column type.

**What it took to make Kani fast.** The first versions did not finish. Each run below was stopped
by hand. The changes are kept, because they are what makes the proofs cheap enough to re-run on
every fault.

| harness | before | change that made it finish | after |
|---|---|---|---|
| encoder obligation | symbolic `Value` variant, mirror on `%` and `*`: CBMC over 10 min at 6.9 GB | the shim's `encode_part` builds each `Value` with a known variant; the mirror uses masks and shifts, and `enc` returns a fixed 9-byte array (both at once, so which mattered is not measured) | 2.5 s |
| decoder (B) | with the `fmt` stub, the hoisted `let` and 10-byte keys: over 11 min at 11 GB | forget each `Value` and `Result` after use | 9.5 s |
| mpedb round trip | with the stub and `forget`: over 3.5 min at 4.9 GB | `with_value_in`: each `Value` built with a known variant | 16 s |

Why these changes work:

- **A symbolic variant.** With one, Kani follows mpedb's TEXT and NUMERIC arms and unrolls their
  loops.
- **Dropping.** Dropping a value whose variant is symbolic makes Kani model every variant's drop,
  `io::Error`'s boxed `dyn` among them. Forgetting is sound here, because no property is about
  memory that these values own.
- **The `fmt` stub.** `std::fmt::format` is stubbed with an empty string from the first decoder
  run on. mpedb formats the message of a `Corrupt` error, which the properties discard, so the stub
  changes no `Ok`/`Err` and no value. Whether it is still needed after `forget` was not measured.
  It is in the trusted list (J6).

## 4. The lenses, in AnTT

Both are lemmas of the Rattle crate (`ffic1/rattle/kc/lemmas/`). AnTT checks them in the same
`rattle-prove` run as the contracts. They are over the same `specs` definitions, so there is no
translation between the lens and the contract. AnTT, not Lean, because of exactly that: in Lean
the lens would be about a re-typed copy of `enc` and `dec`.

### L1: the layout lens (`lemmas/Layout.antt`, generated by `ffic1/gen/layout.py`)

For each `#[repr(C)] pub struct` that crosses, `layout.py` does three things:

1. Reads the Rattle declaration in `lib.rt`, and the Rust declaration between the
   `FFIC1-LAYOUT-BEGIN NAME`/`END` markers in `shim.rs`.
2. Lays both out by the C rules, and matches the fields by name.
3. Emits the AnTT lens and the Rust checks.

The lens has these parts:

- S1 is a model record of the struct's fields.
- S2 is the bytes:
  - **forward** (`NAME-bytes`) is the little-endian fields at Rattle's offsets, with zero padding;
  - **inverse** (`NAME-read`) reads each field at Rust's offsets and sizes.
- R is Unit.
- It proves two laws:
  - **lossless:** `read (bytes m) ≡ m` for every in-range model;
  - **putback:** `bytes (read b) ≡ b` for every byte string whose padding is zero.

| struct | Rattle | Rust | size |
|---|---|---|---|
| `KeyPart` | kind @0 (4), word @8 (8) | same | 16 |
| `Decoded` | len @0 (8), part.kind @8 (4), part.word @16 (8) | same | 24 |

`ffic1/rust/layout_check.rs` (generated) asserts each Rust offset and size with `offset_of!` and
`size_of` in a `const`. So rustc checks that the Rust half of the lens is Rust's real layout. The
Rattle half is `layout.py`'s reading of Rattle's C layout. That is trusted, and tested by the
differential tests, which pass `KeyPart` and `Decoded` by value both ways. The proofs are one
`grind` each.

### L2: the key-bytes lens (`lemmas/Lens.antt`, 42 lines, hand-written)

- S1 = `Typed { ty, kind, word }`, S2 = a key (a list of bytes), R = the column type.
- forward = `enc kind word`, rex = `ty`, inverse `y r` = `dec r y` as a `Typed` at `r`.
- `bytes y` says every item of `y` is below 256.
- `image y r` says `r` is a column type, `y` is bytes, and `dec r y` reads all of `y`.

| law | statement | proof |
|---|---|---|
| round trip | `fits x.ty x.kind x.word → inv (fwd x) (rex x) ≡ x` | `grind` |
| self-delimiting | `fits … → (dec x.ty (fwd x ++ rest)).len ≡ length (fwd x)` for every `rest` | `grind` |
| PutGet (putback) | `image y r → (fwd (inv y r) ≡ y) × (rex (inv y r) ≡ r)` | `grind` in 11 cases by the length of `y` (0 to 9, and 10 or more) |
| forward loses | INT 7 and TIMESTAMP 7 encode the same, and NULL encodes the same in every column | `(refl, refl)` |

Self-delimitation is why mpedb can build composite keys by concatenation. "Forward loses" shows
that R is needed: without the column type the bytes don't give the part back.

## 5. The composed theorem

### 5.1 Statement

Let `P` be the program `ffic1/prog` links. It holds:

- mpedb-types at `70543d176049`;
- `ffic1/rust/shim.rs`;
- the Rattle crate `kc`, compiled by `rattle-build` with the rc3 compiler's baseline arm64 backend.

Write `t ↦ T` for the column-type numbering of `shim::ty_of` (Int64 1, Timestamp 2, Date 3, Time 4,
Bool 5). Write `part_of` and `value_of` for the correspondence between mpedb `Value`s and key parts
in `shim.rs`.

**FFIC1.** Under the trusted base of §5.2, for this build of `P`:

1. **(A and C)** Take any `KeyPart p` and column type `t` with `fits t p.kind p.word`. Then
   `kc_roundtrip(p, t)`, called from Rust, returns `len = |encode_value(value_of p)|` and
   `part = p`. On the way, mpedb's `encode_value` writes exactly `specs.enc p.kind p.word` into
   Rattle's buffer and nothing else.
2. **(B)** Take any key `k` of at most 10 bytes, any position `pos ≤ |k|`, and any kernel column
   type `T`. Then `decode_value_via(kc_decode, k, pos, T)` and mpedb's `decode_value(k, pos, T)`
   both refuse, or both return the same value and the same new position. A decode reads at most 9
   bytes, so a longer key's tail is never read.
3. **(Lenses)** The bytes of `KeyPart` and `Decoded` that one side writes are read by the other as
   the same fields (L1). The key bytes between A and B obey L2's laws.

**How it is put together.**

| step | logic | checked by | statement |
|---|---|---|---|
| T_R | AnTT | `rattle-prove --prove-only`, aarch64-macos | `Contract(mpedb_kc_encode) → Contract(kc_decode) ∧ Contract(kc_roundtrip)`; the import contract is a hypothesis of the crate's theorem |
| L1, L2 | AnTT | the same run | the lens laws of §4 |
| V | AnTT | the same run | the mirror agrees with `specs` on 553 inputs |
| K_A | Kani | `obligation_mpedb_kc_encode` | `shim::mpedb_kc_encode ⊨ ⟦Contract(mpedb_kc_encode)⟧`, for buffers ≤ 16 bytes. Rattle's one call site passes 16 |
| K_B | Kani | `kc_decode_contract_is_mpedb_decode_value::*` | `⟦Contract(kc_decode)⟧ ⟹ decode_value_via = decode_value`, keys ≤ 10 bytes |
| K_C | Kani | `rust_caller_meets_kc_roundtrip_requires::*` | Rust's callers establish `⟦requires(kc_roundtrip)⟧`, and `⟦ensures⟧` gives mpedb's length |

Here `⟦·⟧` is the clause's translation by `obligations.py` into Rust over the mirror.

**The joining argument, on paper, since no tool holds all of it:**

1. **Rust side.** K_A says the Rust function meets `⟦Contract(mpedb_kc_encode)⟧`. If `⟦·⟧` and the
   mirror are faithful (J1, J2), it meets `Contract(mpedb_kc_encode)` as AnTT means it, at the
   values that cross.
2. **What a crossing value means.** A value crossing between a Rattle `KeyPart`/`Decoded` and a
   Rust one means the same fields on both sides. That is L1, plus Rattle's ABI for passing them
   (J3).
3. **Rattle side.** Rattle's `KeyPart` is a model of the bytes. With 1 and 2, the hypothesis of
   T_R holds of the real callee, so T_R gives `Contract(kc_roundtrip)` and `Contract(kc_decode)` of
   the MIR that Rattle proved.
4. **The compiled code.** If the compiled arm64 code behaves as that MIR (J4), the exports keep
   their contracts when Rust calls them.
5. **The B half.** By K_B, keeping `kc_decode`'s contract makes Rust's decoder equal mpedb's.
6. **The C half.** By K_C, Rust's callers meet `kc_roundtrip`'s `requires`, so its `ensures`
   applies. With K_A, that gives item 1 of the statement.

The argument is assume-guarantee: each side's proof assumes the other's contract. It isn't
circular, because no function on either side calls back across the boundary. A is a leaf, and B
and C are called only from Rust. Callbacks would need induction over the call depth (§9).

### 5.2 The trusted base, item by item

| # | trusted | how much | what checks it, short of a proof |
|---|---|---|---|
| J1 | the Rust mirror of `specs` (`rust/spec.rs`) | 103 lines | 553 `refl` vectors in AnTT (F5); the differential test `A encode = specs.enc` |
| J2 | the clause translation (`gen/obligations.py`) | 311 lines | reading `obligations.rs`, which the repo keeps; F4 and F8 carried through |
| J3 | Rattle's ABI and C layout for `repr(C)` structs, `&[u8]`/`&mut [u8]` as pointer and length, `usize` result; that the import resolves to the Rust symbol with that signature (nothing checks the Rust signature of an import: rattle-build writes no shim for it) | the layout rules in `gen/layout.py` (137 lines), and the compiler | L1 for the Rust half (rustc `const` asserts); 119.5 M differential cases through the real calls; F1/F2 |
| J4 | rattle's baseline arm64 backend and the runtime's C half | the compiler | Rattle's own tests; the differential tests. There is no aarch64 verdict here, and an aarch64 verdict would prove MIR only |
| J5 | Kani 0.68.0 and CBMC are sound for this code, and the bounds cover the uses: unwind 13 with unwinding assertions on; `&mut [u8]` ≤ 16 bytes (Rattle passes exactly 16); keys ≤ 10 bytes | the tools | the fault runs: each Kani-caught fault fails the expected harness. A stub can be vacuous (§7, F2) |
| J6 | the `std::fmt::format` stub (an error message's text is not part of any property) | 3 lines | reading |
| J7 | AnTT's checker, rattle-prove, core's cached contracts (`core-4e86…`, made from the same library), and Kani's `std` models | the tools | — |
| J8 | the Rust compiler that builds `P`, and the system linker | the tools | — |
| J9 | the meaning of `value_of`/`part_of`/`ty_of` as *the* correspondence between key parts and mpedb's `Value`s | 33 lines in `shim.rs` (24-62) | it is the statement's vocabulary; K_B and the identity harness use it both ways |

### 5.3 Where the axiom enters, per target, and the choice

**aarch64-macos library proof (chosen).**

- The import's contract is read as a hypothesis of the crate's theorem. Every call to
  `mpedb_kc_encode` in `kc` is proved to meet its `requires`, and may then rely on its `ensures`.
- With `--prove-only` the chain stops after the crate's typing step. It writes no `.verdict.axioms`
  file, so no output of the proof itself names the axiom. Only the source does, and this document.
- The aarch64-macos verdict proves the MIR only, and takes no foreign code: there is no `--image`
  for Mach-O. So a program that imports a foreign function can't get an aarch64 verdict at all.

**x86_64-linux verdict.**

- `rattle verdict --image IMAGE --axiom kc::mpedb_kc_encode` turns each axiom into one `Keeps`
  record (`rattle/logic/foreign/src/Verified.antt`). The claim becomes
  `(foreign : ForeignCode) → Axioms foreign → IsVerifiedBeside foreign …`: the program's MIR keeps
  `main`'s claim whatever the foreign code does, as long as each function keeps its contract. That
  is the closest thing upstream has to a composed theorem.
- But it covers direction A only. A verdict refuses `extern "C" fn` exports. Rattle's
  REFERENCE.md says "One that foreign code calls needs `proved = False`", and `rattle_join`, the
  rule for a library of exports, says "No verdict covers the result". So B and C can't be in any
  verdict, on any target.

**Not run: `--target x86_64-linux`, natively on the Mac.** The pieces exist:

- `rattle-prove --target x86_64-linux` runs natively.
- rustc links static x86_64-linux-musl executables with `rust-lld`. This was probed: a static-pie
  ELF came out.
- `ffic1/x86/` has a `main` program (`kmain`) and a script that makes `kcore`, `kc` without its
  exports.

It was not run, for three reasons:

1. **Cost.** No x86_64-linux core proof made with this compiler is in any cache I may read, and
   the verdict needs core's theorem made with `--sliced`. Core's aarch64 proof, from interface to
   done, spans about 27 minutes in the release's cache (file times 09:45 to 10:12 in
   `rel2/pcache`); how many threads it had is not recorded. My estimate is that the x86 chain at 2
   threads under the fan guard would take well over an hour, before the image is even built.
   That is an estimate, not a measurement.
2. **It would cover only A**, through `main`, which isn't the shape mpedb needs: mpedb calls Rattle,
   not the other way round.
3. **Its output is an x86_64-linux executable,** which this Mac can't run natively.

So the result would be a verdict file that nobody runs, for the less useful direction. The library
proof gets the same Rattle-side theorem on the real target.

`ffic1/x86/` is kept as the starting point, marked untested.

## 6. Tests against mpedb's original Rust

`ffic1/prog` builds the Rattle crate with `rattle-build` (`.prove(true)`, 2 threads). The proof is
part of the build. The final build took 3 m 8 s at `-j 2`, and the run below 56.5 s. Both ran under
`taskpolicy -b` beside two fault runs. On a less busy machine, an earlier build of nearly the same
source took 1 m 52 s, 66.9 s of it the proof. The program links mpedb-types unmodified and runs,
verbatim (`scratch/ffic1/prog-run.log`):

```
PASS  B decode, every key of <= 3 bytes      84215045 cases,        0 mismatches,   38.84 s
PASS  B decode, 8-, 9- and 10-byte keys      29074700 cases,        0 mismatches,   13.21 s
PASS  C round trip through Rust and Rattle      2003014 cases,        0 mismatches,    2.26 s
PASS  A encode = specs.enc (mirror)           1001503 cases,        0 mismatches,    0.16 s
PASS  order: memcmp(keys) = SQL order         3225937 cases,        0 mismatches,    2.06 s
ffic1-prog: 0 of 5 checks failed, 56.5 s
```

- **B, every key of 0-3 bytes:** exhaustive over 16.8 M keys, each at all five column types,
  compared with mpedb's `decode_value`.
- **B, long keys:** 8-, 9- and 10-byte keys (an i64 key one byte short, whole, and with a byte after
  it) with every tag byte, the i64 edges and random tails.
- **C:** for each part, Rattle calls mpedb's encoder through the import and decodes. The same key
  is decoded by Rattle called from Rust and compared with mpedb's value. The parts are the edge
  i64s and 250 k random ones per kind.
- **A:** the shim's bytes against the mirror.
- **Order:** keys compared bytewise against `sql_cmp`.

`--quick` runs the same checks on smaller sets (keys of up to 2 bytes, 2,000 random words per kind), 2.0 M cases in about 1 s. The fault runs use it.

## 7. Fault injection

`ffic1/faults/faults.py` works on a copy for each fault: it makes `cp -Rc` copies of `ffic1/` and
`upstream/` in scratch. It plants the fault, regenerates what a developer would regenerate (layout
lens, obligations, vectors), and then runs every checker on the copy:

- **rattle:** `prove.sh`, which checks the specs, both lenses, the vectors, the contracts and the
  theorem;
- **rustc:** the Kani crate compiles, `const` layout asserts included;
- **kani:** 9 of the 21 harnesses: the generated obligation, and each property at INT and BOOL.
  These two column types reach every arm of the kernel;
- **build:** the combined program builds through `rattle-build`, which proves the Rattle crate
  first;
- **test:** the program's five differential checks, with `--quick`. Where the proof stops the
  build, the program is built again without it (`FFIC1_PROVE=0`), to see what the tests notice by
  themselves.

A checker says FAIL only when it gave a verdict: an error that AnTT or rustc reported, a Kani
`VERIFICATION:- FAILED`, or a mismatch or crash in the program. Anything else, such as a tool that
died or timed out, is ERROR and counts as neither. F0 plants nothing and is the control.

The brief asked for "a lost f32 half". This kernel has no f32, so F2 and F3 lose the high half of
the 64-bit `word` instead: F2 in a declaration, F3 in glue code.

**Which layer catches what.** "caught" means the layer said FAIL; "-" means it passed the fault.

| fault | AnTT (`prove.sh`, and the build) | rustc | Kani | tests (`--quick`) |
|---|---|---|---|---|
| F0 control, nothing planted | - | - | - | - |
| F1 Rust declares `word` before `kind` | **caught**: L1, `lemmas/Layout.antt` | - | - | **caught** |
| F2 Rust declares `word: u32` | **caught**: L1, `lemmas/Layout.antt` | - | **caught**: the import's obligation | **caught**: the program dies |
| F3 glue drops the high half of a returned `word` | - | - | - | **caught, only here** |
| F4 the import's contract says 9 bytes for every value | - | - | **caught, only here**: the import's obligation | - |
| F5 the AnTT spec loses the sign flip | **caught, only here**: the mirror vectors, `lemmas/Vectors.antt` | - | - | - |
| F6 mpedb's encoder writes 8 of 9 bytes | - | - | **caught**: the obligation and three properties at INT | **caught** |
| F7 Rattle's decoder accepts an 8-byte i64 key | **caught**: the theorem of `decode`, `src/lib.rt:69` | - | - | **caught**, after the test was widened (below) |
| F8 a Rust caller breaks `kc_roundtrip`'s `requires` | - | - | **caught, only here**: `rust_caller_meets…` | - |

Output, verbatim but for the line breaks (`scratch/ffic1/faults-{a,b,c,d,e}/results.tsv`, three lanes
side by side under `taskpolicy -b`, so the times are not a benchmark). F2 and F5 are from a second
run, after two bugs in the harness were fixed: two lanes shared a temporary file name, and a proof
report that rattle-build cuts short was read as ERROR. Each fault has its own Cargo target folders.
With a shared one, Cargo reused the previous copy's proof, so an earlier set of rows was thrown away:

```
F0-control
    gen=PASS (2 s)
    rattle=PASS (151 s)
    rustc=PASS (139 s)
    kani=PASS (575 s)
    build=PASS (255 s)
    test=PASS (1 s)
F1-field-swap
    gen=PASS (2 s)
    rattle=FAIL: contracts step (lemmas/Layout.antt) (54 s)
    rustc=PASS (141 s)
    kani=PASS (563 s)
    build=FAIL: contracts step (lemmas/Layout.antt) (211 s)
    test=FAIL: B decode, every key of <= 2 bytes, B decode, 9- and 10-byte keys, C round trip through Rust and Rattle (built without the proof) (1 s)
F2-lost-half
    gen=PASS (2 s)
    rattle=FAIL: contracts step (lemmas/Layout.antt) (63 s)
    rustc=PASS (163 s)
    kani=FAIL: obligations::obligation_mpedb_kc_encode (620 s)
    build=FAIL: contracts step (lemmas/Layout.antt) (200 s)
    test=FAIL: the program died (exit -11) (built without the proof) (0 s)
F3-glue-lost-half
    gen=PASS (2 s)
    rattle=PASS (126 s)
    rustc=PASS (142 s)
    kani=PASS (575 s)
    build=PASS (298 s)
    test=FAIL: B decode, 9- and 10-byte keys, C round trip through Rust and Rattle (1 s)
F4-wrong-contract
    gen=PASS (2 s)
    rattle=PASS (106 s)
    rustc=PASS (143 s)
    kani=FAIL: obligations::obligation_mpedb_kc_encode (559 s)
    build=PASS (292 s)
    test=PASS (1 s)
F5-spec-mistranslated
    gen=PASS (2 s)
    rattle=FAIL: contracts step (lemmas/Vectors.antt) (72 s)
    rustc=PASS (165 s)
    kani=PASS (587 s)
    build=FAIL: contracts step (lemmas/Vectors.antt) (174 s)
    test=PASS (built without the proof) (1 s)
F6-encoder-off-by-one
    gen=PASS (2 s)
    rattle=PASS (95 s)
    rustc=PASS (146 s)
    kani=FAIL: obligations::obligation_mpedb_kc_encode, props::rust_caller_meets_kc_roundtrip_requires::int, props::mpedb_encode_then_decode_is_identity::int, props::mpedb_encode_preserves_order::int (570 s)
    build=PASS (275 s)
    test=FAIL: C round trip through Rust and Rattle, A encode = specs.enc (mirror), order: memcmp(keys) = SQL order (1 s)
F7-decoder-off-by-one
    gen=PASS (2 s)
    rattle=FAIL: theorem step (src/lib.rt) (109 s)
    rustc=PASS (129 s)
    kani=PASS (611 s)
    build=FAIL: theorem step (src/lib.rt) (248 s)
    test=PASS (built without the proof) (1 s)
F8-caller-breaks-requires
    gen=PASS (2 s)
    rattle=PASS (106 s)
    rustc=PASS (167 s)
    kani=FAIL: props::rust_caller_meets_kc_roundtrip_requires::int, props::rust_caller_meets_kc_roundtrip_requires::boolean (535 s)
    build=PASS (290 s)
    test=PASS (1 s)
```

The test column again, on the same copies, after 8-byte keys were added to the second check
(`faults.py --retest`, `scratch/ffic1/faults-{a,b,c,d,e}/retest.tsv`):

```
F0-control  test=PASS (1 s)
F1-field-swap  test=FAIL: B decode, every key of <= 2 bytes, B decode, 8-, 9- and 10-byte keys, C round trip through Rust and Rattle (built without the proof) (1 s)
F2-lost-half  test=FAIL: the program died (exit -11) (built without the proof) (0 s)
F3-glue-lost-half  test=FAIL: B decode, 8-, 9- and 10-byte keys, C round trip through Rust and Rattle (1 s)
F4-wrong-contract  test=PASS (1 s)
F5-spec-mistranslated  test=PASS (built without the proof) (1 s)
F6-encoder-off-by-one  test=FAIL: C round trip through Rust and Rattle, A encode = specs.enc (mirror), order: memcmp(keys) = SQL order (1 s)
F7-decoder-off-by-one  test=FAIL: B decode, 8-, 9- and 10-byte keys (built without the proof) (1 s)
F8-caller-breaks-requires  test=PASS (1 s)
```

What the runs say:

- **No layer is enough alone.** AnTT catches F1, F2, F5 and F7. Kani catches F2, F4, F6 and F8. The
  tests catch F1, F2, F3, F6 and F7. F3, F4, F5 and F8 are each caught by one layer only.
- **F3 passes every proof.** The fault is in the program's own hand-written glue, between the
  proved export and its user. No proof here has that code in scope, so only the differential test
  sees it. Binding code that is neither generated nor proved has to be tested, or removed.
- **F4 is why the generated obligation matters.** Rattle takes the import's contract as an axiom, so
  it accepts a false one and proves the crate from it. The tests pass too, since the code is right
  and only the contract is wrong.
- **F5 and F8 leave the running program correct,** so the tests have nothing to find. F5 changes
  only the spec, and the program has to be built without its proof. F8 is planted in the Kani
  crate's model of a caller, not in the program.
- **F1 is not rustc's to catch.** `layout_check.rs` is regenerated from the edited Rust source and
  agrees with it. L1 compares the two sides, and that is where the swap shows.
- **F7 found a hole in the tests.** The first run passed F7 (the first block above): the keys tried
  had 0-2, 9 and 10 bytes, and never 8. The proof had caught it. The check now has 8-byte keys too.
- **A stub can be vacuous.** In F2 the INT property that uses `kc_decode`'s stub still passes. With
  `word: u32`, the stub's `assume(result.part.word == …)` can't hold for a large word, so Kani drops
  those runs. A stub's `assume` is only sound if the Rust type can hold the contract's result. On
  the clean tree L1 gives that, and Rattle proves that the real function meets the contract.

## 8. Cost of each boundary

Lines are without blank and comment lines. Generated files are counted separately.

| part | hand-written | generated | check time |
|---|---|---|---|
| the vocabulary (`specs/Lib.antt`) | 38 | — | in the Rattle proof |
| the contracts (import 6 lines of clauses, exports 5 + 6) | 17 | — | — |
| the Rattle kernel (`decode`, `flip`, exports) and proof script | 96 (`lib.rt`, code and clauses) + 4 (`proofs/Lib.antt`) | — | 17 s for all of `kc` (`prove.sh`, fresh work folder; core cached) |
| L1 layout lens | 137 (`gen/layout.py`) | 32 AnTT + 9 Rust | in the Rattle proof; rustc |
| L2 key-bytes lens | 42 | — | in the Rattle proof |
| mirror and its check | 103 (`spec.rs`) + 26 (`vectors.py`) + 29 (`vectors_main.rs`) | 1,666 AnTT (553 lemmas) | in the Rattle proof |
| obligations | 311 (`gen/obligations.py`) | 38 Rust | Kani: 2.5 s (import) |
| Rust-side properties | 121 (`props.rs`) + 97 (`shim.rs`) | — | Kani: 423 s wall (230 s in CBMC) for 20 harnesses |
| differential tests | 209 (`prog/src/main.rs`) | — | 56.5 s (full), 1 s (`--quick`) |

The per-boundary cost:

- **One import (A):** 6 lines of clauses. The generated obligation needs nothing more by hand and
  checks in 2.5 s; the generator is a one-off. The shim function is 13 lines, and a 14-line
  `encode_part` helps Kani.
- **One export (B):** 5 lines of clauses. The stub is generated. The Rust property that uses it, "it
  is mpedb's decoder", is 20 lines and about 11 s per column type.
- **One struct:** nothing by hand beyond the two markers in the Rust source. Its lens and Rust
  checks are generated.
- **The vocabulary:** 38 lines of AnTT with a 103-line Rust mirror. The mirror is the largest
  trusted piece per kernel, and it grows with the specs.

## 9. Assessment

**Does this answer upstream's question?** Partly. "Easily" holds for the engineering:

- The contract is written once.
- The foreign side's obligation is generated from it and checked in seconds, by a stock verifier
  on unmodified foreign code.
- A mistake in what the proofs cover is caught before the program runs: the layout (F1, F2), the
  contract (F4), the spec (F5), each side's code (F6, F7) and the Rust caller (F8).
- A mistake in glue that no proof covers is not. F3 passes every proof and is caught only by the
  differential tests, so this recipe doesn't replace them.

But "compose theorems" does not hold in the strict sense:

- The result is three checked artefacts and a paper join (§5.1). No single statement in any logic
  says "this executable meets this contract".
- The join's trusted base is small and listed. Two pieces of it, the mirror and the clause
  translator, exist only because the two logics share nothing.
- On aarch64-macos the compiled code isn't covered by any proof, foreign or not.

**How far it generalises.**

- **C instead of Rust.** It gets easier: CBMC is a C model checker, so the same harnesses work
  without Kani's Rust models. But C has no `&mut` to say what a call may touch, so every pointer
  argument needs the frame assertion this generator writes for `&mut [u8]`, and an explicit
  separation assumption.
- **Ownership and pointers.**
  - Slices and by-value `repr(C)` structs are the easy case covered here.
  - An opaque handle (`extern "Rust" type`, a `Box` that Rattle holds) needs a model of the heap on
    the Kani side and a representation invariant on both. The lens's R would carry the hidden
    state.
  - Lifetimes become an assumption. Rattle's `p.new` is "the value when the borrow ends", and the
    harness has to say when that is.
- **Callbacks.** An `extern "C" fn` argument makes the two proofs mutually dependent. Each side
  assumes the other's contract at a deeper call. That is still assume-guarantee, but it needs an
  induction on call depth, or a proof that the call graph across the boundary has no cycle. The
  generator can already produce both halves (a harness and a stub). The induction would be new,
  and would live in the paper join.
- **Bounds.** Kani is complete here only because the domain is finite and small. A variable-length
  kernel (TEXT, the WAL codec) gets a bounded proof up to some length, plus a paper argument or
  tests beyond it. A deductive verifier (Verus, Creusot, Aeneas) would remove the bound, but needs
  the code rewritten or annotated.

**What Rattle would need for a real composition.**

1. **A verdict with foreign axioms on aarch64-macos:** an `--image` for Mach-O, so that the
   `Axioms foreign → IsVerifiedBeside` form exists on the target people use.
2. **A verdict for libraries with exports.** Each export would keep its contract given the
   axioms, with the export's `requires` as the caller's hypothesis. Today a verdict refuses
   `extern "C" fn`, so direction B has only a library theorem and no verdict on any target.
3. **Contract export:** a machine-readable file of each import's and export's clauses, with the
   definitions they use resolved, such as the AnTT terms or JSON. Tools like `obligations.py`
   would then stop parsing source.
   - rattle-build already prints the clauses into its generated bindings as doc text.
   - The verdict already prints "each axiom, with its type and the definitions that it relies on".
4. **Layout export:** the compiler's own offsets for each `repr(C)` type crossing the boundary.
   The contracts step already writes a `NAME.contracts.layouts`. It is binary and names these
   types; I did not decode it, so whether it has the offsets is not checked. With them, L1 would
   compare the compiler's layout with rustc's instead of a re-implementation of C rules.
5. **Extraction of `specs` to an executable language.** That would let the mirror (J1) be
   generated instead of trusted. Short of that, the `refl`-vector check scales: it costs nothing
   beyond AnTT checking the lemmas.

## Files

| path | what |
|---|---|
| `ffic1/rattle/kc/` | the Rattle crate: `src/lib.rt` (kernel, import, exports), `specs/Lib.antt` (vocabulary), `lemmas/` (L1 generated, L2, vectors generated), `proofs/Lib.antt` |
| `ffic1/rust/` | `shim.rs` (the Rust side of A and B over mpedb), `spec.rs` (the mirror, trusted), `layout_check.rs` (generated) |
| `ffic1/gen/` | `obligations.py`, `layout.py`, `vectors.sh`/`vectors.py`/`vectors_main.rs` |
| `ffic1/kani/` | the Kani crate: `src/obligations.rs` (generated), `src/props.rs`, `run.sh`, `setup.sh` |
| `ffic1/prog/` | the combined program (rattle-build, differential tests) |
| `ffic1/faults/faults.py` | the fault injection |
| `ffic1/x86/` | the untested start of the x86_64-linux verdict path (§5.3) |
| `ffic1/prove.sh`, `ffic1/env.sh` | the Rattle proof on aarch64-macos, and the paths it uses |
