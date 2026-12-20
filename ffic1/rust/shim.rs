// FFIC1: the Rust side of the boundary. Included (by `#[path]`) into both the Kani crate, which
// proves it, and the combined program, which links it, so the bytes that are proved are the bytes
// that run. Everything below the C ABI is mpedb's own code (`mpedb_types::keycode`), unmodified.
//
// The numbering (`kind`, `ty`) is the one in ffic1/rattle/kc/specs/Lib.antt:
//   0 NULL, 1 INT, 2 TIMESTAMP, 3 DATE, 4 TIME, 5 BOOL.

use mpedb_types::keycode::{decode_value, encode_value};
use mpedb_types::{ColumnType, Value};

/// The struct as Rust sees it. ffic1/gen/layout.py reads this declaration and the Rattle one, and the
/// lens in ffic1/rattle/kc/lemmas proves that the bytes of one read back as the other.
// FFIC1-LAYOUT-BEGIN KeyPart
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub struct KeyPart {
    pub kind: u32,
    pub word: u64,
}
// FFIC1-LAYOUT-END

/// The value a part stands for. `None` outside the contract's `specs.valid`.
pub fn value_of(p: KeyPart) -> Option<Value> {
    let x = p.word as i64;
    match (p.kind, p.word) {
        (0, 0) => Some(Value::Null),
        (1, _) => Some(Value::Int(x)),
        (2, _) => Some(Value::Timestamp(x)),
        (3, _) => Some(Value::Date(x)),
        (4, _) => Some(Value::Time(x)),
        (5, 0) => Some(Value::Bool(false)),
        (5, 1) => Some(Value::Bool(true)),
        _ => None,
    }
}

/// The part of a value, for the five fixed-width classes of this kernel.
pub fn part_of(v: &Value) -> Option<KeyPart> {
    let p = |kind, word| Some(KeyPart { kind, word });
    match v {
        Value::Null => p(0, 0),
        Value::Int(x) => p(1, *x as u64),
        Value::Timestamp(x) => p(2, *x as u64),
        Value::Date(x) => p(3, *x as u64),
        Value::Time(x) => p(4, *x as u64),
        Value::Bool(b) => p(5, *b as u64),
        _ => None,
    }
}

/// The column type number of the kernel, for mpedb's column type.
pub fn ty_of(t: ColumnType) -> Option<u32> {
    match t {
        ColumnType::Int64 => Some(1),
        ColumnType::Timestamp => Some(2),
        ColumnType::Date => Some(3),
        ColumnType::Time => Some(4),
        ColumnType::Bool => Some(5),
        _ => None,
    }
}

/// mpedb's `encode_value` of the value `p` stands for; false outside `specs.valid`. Each arm calls
/// mpedb with a value of one variant, which is `value_of` then `encode_value`, and lets Kani see
/// which arm of mpedb's match runs.
pub fn encode_part(p: KeyPart, buf: &mut Vec<u8>) -> bool {
    let x = p.word as i64;
    match (p.kind, p.word) {
        (0, 0) => encode_value(buf, &Value::Null),
        (1, _) => encode_value(buf, &Value::Int(x)),
        (2, _) => encode_value(buf, &Value::Timestamp(x)),
        (3, _) => encode_value(buf, &Value::Date(x)),
        (4, _) => encode_value(buf, &Value::Time(x)),
        (5, 0) => encode_value(buf, &Value::Bool(false)),
        (5, 1) => encode_value(buf, &Value::Bool(true)),
        _ => return false,
    }
    true
}

/// A: the import that Rattle calls. A slice crosses as its address and length.
///
/// # Safety
/// `out` points to `out_len` writable bytes (Rattle passes a `&mut [u8]`).
#[no_mangle]
pub unsafe extern "C" fn mpedb_kc_encode(part: KeyPart, out: *mut u8, out_len: usize) -> usize {
    let mut buf = Vec::with_capacity(9);
    if !encode_part(part, &mut buf) {
        return 0;
    }
    if buf.len() > out_len {
        return 0;
    }
    let out = core::slice::from_raw_parts_mut(out, out_len);
    out[..buf.len()].copy_from_slice(&buf);
    buf.len()
}

/// What Rattle's `kc_decode` returns, as Rust sees it.
// FFIC1-LAYOUT-BEGIN Decoded
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub struct Decoded {
    pub len: usize,
    pub part: KeyPart,
}
// FFIC1-LAYOUT-END

/// B: mpedb's `decode_value(buf, pos, ty)` for this kernel's column types, through a decoder with
/// Rattle's `kc_decode` signature (Rattle's export in the program, its contract in the proofs).
pub fn decode_value_via(
    dec: impl Fn(&[u8], u32) -> Decoded,
    buf: &[u8],
    pos: &mut usize,
    ty: ColumnType,
) -> Option<Value> {
    let t = ty_of(ty)?;
    let rest = buf.get(*pos..)?;
    let d = dec(rest, t);
    if d.len == 0 {
        return None;
    }
    let v = value_of(d.part)?;
    *pos += d.len;
    Some(v)
}

/// mpedb's own decoder with the same result type, for comparisons.
pub fn decode_value_mpedb(buf: &[u8], pos: &mut usize, ty: ColumnType) -> Option<Value> {
    decode_value(buf, pos, ty).ok()
}
