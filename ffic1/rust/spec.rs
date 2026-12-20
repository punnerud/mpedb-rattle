// FFIC1: the Rust mirror of ffic1/rattle/kc/specs/Lib.antt, and of the few prelude functions the
// contract uses. TRUSTED TRANSLATION: written by hand, one definition per AnTT definition, in the
// same order and shape. ffic1/gen/vectors.py checks it against AnTT itself on a set of values: it
// runs these functions and writes their answers as `refl` lemmas that AnTT has to accept
// (ffic1/rattle/kc/lemmas/Vectors.antt).
//
// AnTT's numbers are naturals, so arithmetic here is on u128, where none of it can overflow. Three
// identities keep the formulas small for Kani, each exact on the values that reach it: `x % 2^64`
// is `x & (2^64 - 1)`, `n * 256 + b` is `(n << 8) | b` for a byte b, and `n / 2^k % 256` is the
// low byte of `n >> k`. A key is at most 9 bytes, so `enc` gives a fixed array and its length.

#![allow(dead_code)]

/// `take n xs` of AnTT's native.List: the first n items, or all of them.
pub fn take(n: u128, xs: &[u8]) -> &[u8] {
    &xs[..core::cmp::min(n, xs.len() as u128) as usize]
}

/// `drop n xs`: all but the first n items, or none.
pub fn drop(n: u128, xs: &[u8]) -> &[u8] {
    &xs[core::cmp::min(n, xs.len() as u128) as usize..]
}

/// `get_or xs i d`.
pub fn get_or(xs: &[u8], i: u128, d: u128) -> u128 {
    if i < xs.len() as u128 { xs[i as usize] as u128 } else { d }
}

/// core's `specs.bits.big_endian count n`: n / 2^(8(count-1)) % 256 first.
pub fn big_endian(count: u32, n: u128, out: &mut Key) {
    let mut c = count;
    while c > 0 {
        c -= 1;
        out.push((n >> (8 * c)) as u8);
    }
}

/// core's `specs.bits.of_big_endian`.
pub fn of_big_endian(bytes: &[u8]) -> u128 {
    let mut n: u128 = 0;
    for &b in bytes {
        n = (n << 8) | b as u128;
    }
    n
}

/// `flip word = (word + 2 ^ 63) % 2 ^ 64`
pub fn flip(word: u128) -> u128 {
    (word + (1u128 << 63)) & ((1u128 << 64) - 1)
}

/// `valid kind word`
pub fn valid(kind: u128, word: u128) -> bool {
    if kind == 0 {
        word == 0
    } else if kind <= 4 {
        word < (1u128 << 64)
    } else if kind == 5 {
        word <= 1
    } else {
        false
    }
}

/// `fits ty kind word`
pub fn fits(ty: u128, kind: u128, word: u128) -> bool {
    valid(kind, word) && 1 <= ty && ty <= 5 && (kind == 0 || kind == ty)
}

/// A list of at most 9 bytes.
#[derive(Clone, Copy, Debug)]
pub struct Key {
    bytes: [u8; 9],
    len: usize,
}

impl Key {
    pub fn push(&mut self, b: u8) {
        self.bytes[self.len] = b;
        self.len += 1;
    }
}

impl core::ops::Deref for Key {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

/// `enc kind word`
pub fn enc(kind: u128, word: u128) -> Key {
    let mut out = Key { bytes: [0; 9], len: 0 };
    if kind == 0 {
        out.push(0);
    } else if kind <= 4 {
        out.push(1);
        big_endian(8, flip(word), &mut out);
    } else {
        out.push(1);
        out.push(word as u8); // AnTT: `word ∷ []`, a byte only where `valid` holds
    }
    out
}

/// `Decoded`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpecDecoded {
    pub len: u128,
    pub kind: u128,
    pub word: u128,
}

/// `corrupt`
pub const CORRUPT: SpecDecoded = SpecDecoded { len: 0, kind: 0, word: 0 };

/// `dec ty key`
pub fn dec(ty: u128, key: &[u8]) -> SpecDecoded {
    let len = key.len() as u128;
    let tag = get_or(key, 0, 0);
    if len < 1 {
        CORRUPT
    } else if tag == 0 {
        SpecDecoded { len: 1, kind: 0, word: 0 }
    } else if tag == 1 && 1 <= ty && ty <= 4 {
        if len < 9 {
            CORRUPT
        } else {
            SpecDecoded { len: 9, kind: ty, word: flip(of_big_endian(take(8, drop(1, key)))) }
        }
    } else if tag == 1 && ty == 5 {
        if len < 2 {
            CORRUPT
        } else if get_or(key, 1, 0) <= 1 {
            SpecDecoded { len: 2, kind: 5, word: get_or(key, 1, 0) }
        } else {
            CORRUPT
        }
    } else {
        CORRUPT
    }
}
