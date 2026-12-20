import os, re, sys, tomllib, json
root = sys.argv[1]
crates = sorted(os.listdir(os.path.join(root, 'crates')))
pats = {
 'unsafe_blk': r'\bunsafe\s*\{',
 'unsafe_fn': r'\bunsafe\s+(extern\s+"C"\s+)?fn\b',
 'unsafe_impl': r'\bunsafe\s+impl\b',
 'atomic': r'\bAtomic(U8|U16|U32|U64|Usize|I32|I64|Bool|Ptr|Isize)\b',
 'fence': r'\b(fence|compiler_fence)\s*\(',
 'mmap': r'\b(mmap|munmap|MAP_SHARED|MmapMut|memmap2|msync|madvise|shm_open|ftruncate)\b',
 'futex': r'\b(futex|FUTEX_\w+|__ulock_wait|__ulock_wake|ulock|os_sync_wait_on_address|WaitOnAddress)\b',
 'filelock': r'\b(flock|F_SETLK\w*|F_OFD_\w+|lockf|LOCK_EX|LOCK_SH|fcntl)\b',
 'threads': r'\b(thread::spawn|thread::scope|std::thread|rayon|crossbeam)\b',
 'process': r'\b(libc::fork|fork\(\)|Command::new|getpid|kill\(|waitpid|posix_spawn)\b',
 'ffi': r'(extern\s+"C"|#\[no_mangle\]|#\[unsafe\(no_mangle\)\]|\bpyo3\b|#\[pyfunction\]|#\[pymethods\]|wasm_bindgen)',
 'libc': r'\blibc::',
 'async': r'(\basync\s+fn\b|\.await\b|\btokio::)',
 'macro_rules': r'\bmacro_rules!',
 'generic_impl': r'\bimpl\s*<',
 'dyn': r'\bdyn\s+\w',
 'transmute': r'\btransmute\b',
 'raw_ptr': r'\*(const|mut)\s+\w',
}
cre = {k: re.compile(v) for k, v in pats.items()}
out = []
for c in crates:
    d = os.path.join(root, 'crates', c)
    ct = os.path.join(d, 'Cargo.toml')
    if not os.path.exists(ct): continue
    with open(ct, 'rb') as f: t = tomllib.load(f)
    def deps(sec):
        r = {}
        for k, v in t.get(sec, {}).items():
            r[k] = v if isinstance(v, str) else {kk: vv for kk, vv in v.items() if kk in ('optional','features','workspace','path','version','default-features')}
        for tk, tv in t.get('target', {}).items():
            for k, v in tv.get(sec, {}).items():
                r[k + '@' + tk] = v if isinstance(v, str) else {kk: vv for kk, vv in v.items() if kk in ('optional','workspace','path','version')}
        return r
    rec = {'crate': c, 'deps': deps('dependencies'), 'dev': deps('dev-dependencies'), 'build_deps': deps('build-dependencies'),
           'lib': t.get('lib', {}), 'features': list(t.get('features', {}).keys()), 'build_rs': os.path.exists(os.path.join(d, 'build.rs')) or 'build' in t.get('package', {})}
    counts = {k: 0 for k in pats}
    lines = {'src': 0, 'tests': 0, 'other': 0}
    files = {k: {} for k in pats}
    for dp, dn, fn in os.walk(d):
        dn[:] = [x for x in dn if x not in ('target', '.git', 'node_modules')]
        for f in fn:
            if not f.endswith('.rs'): continue
            p = os.path.join(dp, f)
            rel = os.path.relpath(p, d)
            kind = 'src' if rel.startswith('src') or rel == 'build.rs' else ('tests' if rel.startswith('tests') else 'other')
            with open(p, encoding='utf-8', errors='replace') as fh: txt = fh.read()
            lines[kind] += txt.count('\n')
            if kind != 'src': continue
            # strip line comments roughly
            body = re.sub(r'//[^\n]*', '', txt)
            for k, r in cre.items():
                n = len(r.findall(body))
                if n:
                    counts[k] += n
                    files[k][rel] = n
    rec['lines'] = lines; rec['counts'] = counts
    rec['top_files'] = {k: sorted(v.items(), key=lambda x: -x[1])[:4] for k, v in files.items() if v}
    out.append(rec)
json.dump(out, sys.stdout, indent=1, default=str)
