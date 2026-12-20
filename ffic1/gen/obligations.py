#!/usr/bin/env python3
"""FFIC1: turn the boundary contracts written in Rattle into Kani code for the Rust side.

    python3 -I ffic1/gen/obligations.py ffic1/rattle/kc/src/lib.rt > ffic1/kani/src/obligations.rs

For every function in an `unsafe extern "C"` block (Rattle calls Rust) it writes a Kani proof
harness: arbitrary arguments, `kani::assume` of the `requires`, the call, `assert!` of every
`ensures`, and a frame check that nothing outside a `&mut [u8]` changed (Rattle's meaning of the
type). For every exported `extern "C" fn` (Rust calls Rattle) it writes a contract stub: `assert!`
of the `requires` (the Rust caller's obligation), then an arbitrary result constrained by
`kani::assume` of the `ensures` (what Rust may rely on).

TRUSTED TRANSLATION. It knows only the clause language FFIC1 uses: `×`, `≡`, `≤`, `<`,
application, field access, numbers and `true`, the prelude's `length` and `take`, and the spec
functions in SPECS below, whose Rust mirrors are in ffic1/rust/spec.rs. Anything else stops it.
"""
import re
import sys

# AnTT spec name -> (Rust mirror, result sort). Sorts: num (u128), list (&[u8]), bool, dec.
SPECS = {
    "specs.valid": ("spec::valid", "bool"),
    "specs.fits": ("spec::fits", "bool"),
    "specs.enc": ("spec::enc", "list"),
    "specs.dec": ("spec::dec", "dec"),
    "specs.flip": ("spec::flip", "num"),
}
PRELUDE = {"length": "list->num", "take": "num,list->list"}
SCALARS = {"u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32", "i64", "bool"}
STRUCT_FIELDS = {  # the repr(C) structs of the crate, as the clauses reach into them
    "KeyPart": {"kind": "num", "word": "num"},
    "Decoded": {"len": "num", "part": "KeyPart"},
}
DEC_FIELDS = {"len", "kind", "word"}


def fail(msg):
    sys.exit(f"obligations.py: {msg}")


# ---------------------------------------------------------------- reading the Rattle source

def strip_comments(text):
    return re.sub(r"//[^\n]*", "", text)


def balanced(text, i, open_c="{", close_c="}"):
    """text[i] is open_c; return the index just past its matching close_c."""
    depth = 0
    for j in range(i, len(text)):
        if text[j] == open_c:
            depth += 1
        elif text[j] == close_c:
            depth -= 1
            if depth == 0:
                return j + 1
    fail("unbalanced braces")


def clauses(tail):
    """`requires {..}` / `ensures NAME? {..}` clauses at the start of `tail`, in order."""
    out = []
    pos = 0
    while True:
        m = re.match(r"\s*(requires|ensures)\s*(\w+)?\s*\{", tail[pos:])
        if not m:
            return out, pos
        start = pos + m.end() - 1
        end = balanced(tail, start)
        out.append((m.group(1), " ".join(tail[start + 1:end - 1].split())))
        pos = end


def params(text):
    ps = []
    for p in [x.strip() for x in text.split(",") if x.strip()]:
        name, ty = [x.strip() for x in p.split(":", 1)]
        ps.append((name, ty))
    return ps


def functions(src):
    src = strip_comments(src)
    imports, exports = [], []
    for m in re.finditer(r'unsafe extern "C"\s*\{', src):
        body = src[m.end() - 1:balanced(src, m.end() - 1)]
        for f in re.finditer(r"fn\s+(\w+)\s*\(([^)]*)\)\s*(->\s*([\w\[\]&]+))?", body):
            cl, _ = clauses(body[f.end():])
            imports.append((f.group(1), params(f.group(2)), f.group(4) or "()", cl))
    for f in re.finditer(r'pub extern "C" fn\s+(\w+)\s*\(([^)]*)\)\s*(->\s*([\w\[\]&]+))?', src):
        cl, _ = clauses(src[f.end():])
        exports.append((f.group(1), params(f.group(2)), f.group(4) or "()", cl))
    return imports, exports


# ---------------------------------------------------------------- the clause language

TOKEN = re.compile(r"\s*(×|≡|≤|<|\(|\)|[0-9]+|[A-Za-z_][\w\-]*(?:\.[A-Za-z_][\w\-]*)*|\.\w+)")


def tokens(text):
    pos, out = 0, []
    while pos < len(text):
        m = TOKEN.match(text, pos)
        if not m:
            if text[pos:].strip() == "":
                break
            fail(f"can't read {text[pos:]!r}")
        out.append(m.group(1))
        pos = m.end()
    return out


class Parser:
    def __init__(self, toks, env):
        self.t, self.i, self.env = toks, 0, env

    def peek(self):
        return self.t[self.i] if self.i < len(self.t) else None

    def take(self, want=None):
        tok = self.peek()
        if want is not None and tok != want:
            fail(f"expected {want!r}, got {tok!r}")
        self.i += 1
        return tok

    def conj(self):
        parts = [self.rel()]
        while self.peek() == "×":
            self.take()
            parts.append(self.rel())
        for x in parts:
            if x[1] != "bool":
                fail("a clause part that is not a proposition")
        return [x[0] for x in parts]

    def rel(self):
        a = self.app()
        op = self.peek()
        if op in ("≡", "≤", "<"):
            self.take()
            b = self.app()
            return (compare(op, a, b), "bool", None)
        return a

    def app(self):
        head = self.atom()
        args = []
        while self.peek() not in (None, "×", "≡", "≤", "<", ")"):
            args.append(self.atom())
        if not args:
            return head
        name = head[2]
        if name in SPECS:
            rust, sort = SPECS[name]
            return (f"{rust}({', '.join(as_arg(a) for a in args)})", sort, None)
        if name == "length":
            (x,) = args
            need(x, "list")
            return (f"({x[0]}).len() as u128", "num", None)
        if name == "take":
            n, x = args
            need(n, "num")
            need(x, "list")
            return (f"spec::take({n[0]}, {as_slice(x)})", "list", None)
        fail(f"unknown function {name}")

    def atom(self):
        tok = self.take()
        if tok == "(":
            parts = [self.rel()]
            while self.peek() == "×":
                self.take()
                parts.append(self.rel())
            self.take(")")
            if len(parts) == 1:
                inner = parts[0]
            else:
                for x in parts:
                    need(x, "bool")
                inner = ("(" + " && ".join(x[0] for x in parts) + ")", "bool", None)
            while self.peek() and self.peek().startswith("."):
                inner = field(inner, self.take()[1:])
            return inner
        if tok.isdigit():
            return (f"{tok}u128", "num", None)
        if tok == "true":
            return ("true", "bool", None)
        if tok in SPECS or tok in PRELUDE:
            return (None, "fn", tok)
        return self.env.path(tok)


def need(x, sort):
    if x[1] != sort:
        fail(f"expected a {sort}, got {x[1]} ({x[0]})")


def as_slice(x):
    return f"&{x[0]}[..]" if x[1] == "list" else x[0]


def as_arg(x):
    return as_slice(x) if x[1] == "list" else x[0]


def field(x, name):
    if x[1] == "dec" and name in DEC_FIELDS:
        return (f"({x[0]}).{name}", "num", None)
    fail(f"no field {name} of {x}")


def compare(op, a, b):
    if a[1] == "list" and b[1] == "list" and op == "≡":
        return f"({as_slice(a)} == {as_slice(b)})"
    if a[1] == b[1] == "num":
        return f"({a[0]} {dict(zip('≡≤<', ['==', '<=', '<']))[op]} {b[0]})"
    if a[1] == b[1] == "bool" and op == "≡":
        return f"({a[0]} == {b[0]})"
    fail(f"can't compare {a} {op} {b}")


class Env:
    """How the parameters, `result` and their fields read in Rust, at one point of a harness."""

    def __init__(self, ps, ret, mode):
        self.ps = dict(ps)
        self.ret = ret
        self.mode = mode  # "pre" (requires) or "post" (ensures)

    def path(self, tok):
        parts = tok.split(".")
        root, rest = parts[0], parts[1:]
        if root == "result":
            ty = self.ret
            expr = "result"
        elif root in self.ps:
            ty = self.ps[root]
            expr = root
        else:
            fail(f"unknown name {root}")
        if ty in ("&[u8]", "&mut [u8]"):
            (which,) = rest
            if ty == "&[u8]" and which == "now":
                return (f"{root}", "list", None)
            if ty == "&mut [u8]" and which in ("old", "new"):
                if which == "new" and self.mode == "pre":
                    fail(f"{tok} in a requires")
                return (f"{root}_{which}", "list", None)
            fail(f"can't read {tok}")
        for f in rest:
            fields = STRUCT_FIELDS.get(ty)
            if fields is None or f not in fields:
                fail(f"no field {f} in {ty}")
            expr, ty = f"{expr}.{f}", fields[f]
        if ty in SCALARS or ty == "num":
            return (f"({expr} as u128)", "num", None)
        fail(f"{tok} is a {ty}, not a number")


def translate(clause_text, env):
    p = Parser(tokens(clause_text), env)
    parts = p.conj()
    if p.peek() is not None:
        fail(f"left over: {p.t[p.i:]}")
    return parts


# ---------------------------------------------------------------- writing Kani code


def spec_calls(text):
    """The outermost `spec::f(...)` calls in a Rust expression, as written."""
    out, i = [], 0
    while (i := text.find("spec::", i)) >= 0:
        j = text.index("(", i)
        depth = 0
        for k in range(j, len(text)):
            depth += {"(": 1, ")": -1}.get(text[k], 0)
            if depth == 0:
                break
        out.append(text[i:k + 1])
        i = k + 1
    return out


def hoist(conds, tag):
    """Binds each spec call that the conditions repeat to a `let`, so Kani evaluates it once (the
    conditions name only parameters and the result, which are fixed by then). Gives the `let`s and
    the conditions that use them."""
    seen = {}
    for c in conds:
        for call in spec_calls(c):
            seen[call] = seen.get(call, 0) + 1
    lets = []
    for n, call in enumerate(x for x, k in seen.items() if k > 1):
        var = f"{tag}{n}"
        lets.append(f"    let {var} = {call};")
        conds = [c.replace(call, var) for c in conds]
    return lets, conds


def clause_lines(cl, which, env, macro, tag):
    texts, conds = [], []
    for kind, text in cl:
        if kind == which:
            for c in translate(text, env):
                texts.append(text)
                conds.append(c)
    lets, conds = hoist(conds, tag)
    return lets + [f"    {macro}({c}); // {which} {{ {t} }}" for c, t in zip(conds, texts)]

CAP = 16  # the largest `&mut [u8]` a harness gives the Rust side


def harness(name, ps, ret, cl):
    lines = [f"/// Generated from the contract of `{name}` in ffic1/rattle/kc/src/lib.rt.",
             "#[kani::proof]", "#[kani::unwind(13)]", f"fn obligation_{name}() {{"]
    call = []
    for pname, ty in ps:
        if ty == "&mut [u8]":
            lines += [f"    let mut {pname}_buf: [u8; {CAP}] = kani::any();",
                      f"    let {pname}_len: usize = kani::any();",
                      f"    kani::assume({pname}_len <= {CAP});",
                      f"    let {pname}_before = {pname}_buf;",
                      f"    let {pname}_old = &{pname}_before[..{pname}_len];"]
            call += [f"{pname}_buf.as_mut_ptr()", f"{pname}_len"]
        elif ty == "&[u8]":
            lines += [f"    let {pname}_buf: [u8; {CAP}] = kani::any();",
                      f"    let {pname}_len: usize = kani::any();",
                      f"    kani::assume({pname}_len <= {CAP});",
                      f"    let {pname} = &{pname}_buf[..{pname}_len];"]
            call += [f"{pname}.as_ptr()", f"{pname}_len"]
        else:
            lines.append(f"    let {pname}: {ty} = kani::any();")
            call.append(pname)
    lines += clause_lines(cl, "requires", Env(ps, ret, "pre"), "kani::assume", "pre")
    lines.append(f"    let result = unsafe {{ {name}({', '.join(call)}) }};")
    for pname, ty in ps:
        if ty == "&mut [u8]":
            lines += [f"    let {pname}_new = &{pname}_buf[..{pname}_len];",
                      f"    // Rattle's `&mut [u8]`: nothing past the slice may change",
                      f"    assert!({pname}_buf[{pname}_len..] == {pname}_before[{pname}_len..]);"]
    lines += clause_lines(cl, "ensures", Env(ps, ret, "post"), "assert!", "post")
    lines.append("}")
    return "\n".join(lines)


def stub(name, ps, ret, cl):
    sig = ", ".join(f"{p}: {t}" for p, t in ps)
    lines = [f"/// Generated from the contract of the Rattle export `{name}`: what Rust must meet, and",
             "/// what it may rely on.",
             f"pub fn {name}_contract({sig}) -> {ret} {{"]
    lines += clause_lines(cl, "requires", Env(ps, ret, "pre"), "assert!", "pre")
    lines.append(f"    let result: {ret} = kani::any();")
    lines += clause_lines(cl, "ensures", Env(ps, ret, "post"), "kani::assume", "post")
    lines += ["    result", "}"]
    return "\n".join(lines)


def main():
    (path,) = sys.argv[1:]
    imports, exports = functions(open(path, encoding="utf-8").read())
    print("// GENERATED by ffic1/gen/obligations.py from ffic1/rattle/kc/src/lib.rt. Do not edit.")
    print("#![allow(unused_parens, clippy::all)]")
    print("use crate::shim::*;")
    print("use crate::spec;")
    print()
    for f in imports:
        print(harness(*f))
        print()
    for f in exports:
        print(stub(*f))
        print()


if __name__ == "__main__":
    main()
