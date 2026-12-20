//! FFIC1: Kani proofs that the composition needs beyond the generated obligations. Each one is about
//! mpedb's unmodified `encode_value` / `decode_value` or about the generated contract stubs.
//!
//! Every property is stated for one column type at a time (the macro at the end makes a harness per
//! type): with the type a constant, CBMC follows only the arms of mpedb's `match` that can run, where
//! a symbolic type made it unroll the TEXT, BLOB and NUMERIC arms too (minutes and GBs instead of
//! seconds). Together the five harnesses of a property cover every column type of the kernel.
//!
//! Each harness also stubs `std::fmt::format` with a function that gives an empty string: mpedb's
//! decoder formats the message of a `Corrupt` error, which these properties discard (`.ok()`), and
//! Kani's model of `fmt` is costly. The stub changes no `Ok`/`Err` and no value (run with
//! `-Z stubbing`). And a harness forgets each `Value` and `Result` it is done with: dropping one
//! whose variant is symbolic makes Kani model the drop of every variant, `io::Error`'s boxed `dyn`
//! included. Nothing in these values owns memory that a property is about.

use crate::obligations::{kc_decode_contract, kc_roundtrip_contract};
use crate::shim::*;
use mpedb_types::keycode::{decode_value, encode_value};
use mpedb_types::{ColumnType, Value};
use std::cmp::Ordering;

/// Calls `f` on any value that fits column `ty`: NULL, or a value of the column's own class (any
/// i64, or any bool), with its key part. Each call builds one variant of `Value`, so that on each
/// path Kani knows which arm of mpedb's `match` runs; with a symbolic variant it unrolls the loops
/// of the TEXT and NUMERIC arms too (minutes and GBs where this takes seconds).
fn with_value_in(ty: ColumnType, mut f: impl FnMut(KeyPart, Value)) {
    let x: i64 = kani::any();
    let p = |v: &Value| part_of(v).unwrap();
    if kani::any() {
        f(p(&Value::Null), Value::Null);
        return;
    }
    match ty {
        ColumnType::Int64 => f(p(&Value::Int(x)), Value::Int(x)),
        ColumnType::Timestamp => f(p(&Value::Timestamp(x)), Value::Timestamp(x)),
        ColumnType::Date => f(p(&Value::Date(x)), Value::Date(x)),
        ColumnType::Time => f(p(&Value::Time(x)), Value::Time(x)),
        _ => {
            let b: bool = kani::any();
            f(p(&Value::Bool(b)), Value::Bool(b))
        }
    }
}

/// mpedb's `decode_value`, as the key part it gives (None if it refuses), and the position.
fn mpedb_decode(key: &[u8], pos: &mut usize, ty: ColumnType) -> Option<Option<KeyPart>> {
    let r = decode_value(key, pos, ty);
    let p = match &r {
        Ok(v) => Some(part_of(v)),
        Err(_) => None,
    };
    core::mem::forget(r);
    p
}

const KEY: usize = 10; // a decode reads at most 9 bytes after its position, so one more is never read

/// B: Rattle's `kc_decode`, as its contract describes it, is mpedb's `decode_value` at column `ty`:
/// the same value and the same new position, or both refuse. For every key of up to 10 bytes and
/// every start position in it (a decode reads at most 9 bytes, so longer keys add only bytes that
/// neither side reads).
fn kc_decode_contract_is_mpedb_decode_value(ty: ColumnType) {
    let buf: [u8; KEY] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= KEY);
    let key = &buf[..len];
    let start: usize = kani::any();
    kani::assume(start <= len);
    let (mut p1, mut p2) = (start, start);
    let ours = decode_value_via(kc_decode_contract, key, &mut p1, ty);
    let ours_part = ours.as_ref().map(part_of);
    core::mem::forget(ours);
    let theirs = mpedb_decode(key, &mut p2, ty);
    assert!(ours_part == theirs);
    assert!(theirs.is_none_or(|p| p.is_some())); // nothing outside the kernel
    if ours_part.is_some() {
        assert!(p1 == p2);
    }
}

/// C from Rust's side: Rust's caller meets `kc_roundtrip`'s `requires` for every value in a column
/// it fits (the stub asserts it), and gets the value back.
fn rust_caller_meets_kc_roundtrip_requires(ty: ColumnType) {
    with_value_in(ty, |p, v| {
        let d = kc_roundtrip_contract(p, ty_of(ty).unwrap());
        let mut buf = Vec::new();
        encode_value(&mut buf, &v);
        core::mem::forget(v);
        assert!(d.len == buf.len());
        assert!(d.part == p);
    })
}

/// mpedb's own round trip for these key parts, with any byte after the key (composite keys).
fn mpedb_encode_then_decode_is_identity(ty: ColumnType) {
    with_value_in(ty, |p, v| {
        let mut buf = Vec::new();
        encode_value(&mut buf, &v);
        core::mem::forget(v);
        let n = buf.len();
        let extra: u8 = kani::any();
        if kani::any() {
            buf.push(extra);
        }
        let mut pos = 0;
        let back = mpedb_decode(&buf, &mut pos, ty);
        assert!(back == Some(Some(p)));
        assert!(pos == n);
    })
}

/// The headline property of keycode.rs:1-10 for these parts: bytewise order of the keys is SQL
/// order with NULLS FIRST, for every pair of values of one column type.
fn mpedb_encode_preserves_order(ty: ColumnType) {
    with_value_in(ty, |_, a| {
        with_value_in(ty, |_, b| {
            let (mut ka, mut kb) = (Vec::new(), Vec::new());
            encode_value(&mut ka, &a);
            encode_value(&mut kb, &b);
            let want = match (&a, &b) {
                (Value::Null, Value::Null) => Ordering::Equal,
                (Value::Null, _) => Ordering::Less,
                (_, Value::Null) => Ordering::Greater,
                _ => a.sql_cmp(&b).unwrap().unwrap(),
            };
            core::mem::forget(b);
            assert!(ka.as_slice().cmp(kb.as_slice()) == want);
        });
        core::mem::forget(a);
    })
}

/// The stub for `std::fmt::format` (see the module comment).
pub fn no_format(_: std::fmt::Arguments<'_>) -> String {
    String::new()
}

macro_rules! per_column {
    ($prop:ident: $($name:ident = $ty:ident),*) => {
        pub mod $prop {
            use super::*;
            $(
                #[kani::proof]
                #[kani::unwind(13)]
                #[kani::stub(std::fmt::format, super::no_format)]
                fn $name() {
                    super::$prop(ColumnType::$ty)
                }
            )*
        }
    };
}

per_column!(kc_decode_contract_is_mpedb_decode_value:
    int = Int64, timestamp = Timestamp, date = Date, time = Time, boolean = Bool);
per_column!(rust_caller_meets_kc_roundtrip_requires:
    int = Int64, timestamp = Timestamp, date = Date, time = Time, boolean = Bool);
per_column!(mpedb_encode_then_decode_is_identity:
    int = Int64, timestamp = Timestamp, date = Date, time = Time, boolean = Bool);
per_column!(mpedb_encode_preserves_order:
    int = Int64, timestamp = Timestamp, date = Date, time = Time, boolean = Bool);
