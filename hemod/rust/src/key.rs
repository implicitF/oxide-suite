//! The one definition of which compiles may use a PCH and which may share one. The
//! wrapper uses it directly and the planner asks `hemod-key`, so they can't disagree.
//!
//! The key is the SHA-256 of these strings, each followed by a NUL byte: "hemod-key-1",
//! the working directory, one entry per variable in ENV ("NAME=value", or "NAME" if
//! unset), then every argument after the compiler's name, in order, except those in DROP
//! and the source file.
//!
//! Only options listed here are accepted. A compile with any other option gets no key.
//! That costs only speed, while a wrong key can silently change the program. Before adding
//! an option, check that it can't make Clang read a file or run in another mode.

use crate::sha256::Sha256;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;

/// Environment variables that change what Clang reads or produces.
const ENV: [&str; 6] = ["CPATH", "CPLUS_INCLUDE_PATH", "CLANG_NO_DEFAULT_CONFIG", "HOME", "SOURCE_DATE_EPOCH", "HEMOD_REAL_CXX"];

/// Options that only say where output goes. With `true`, the next argument belongs to it.
/// Not -MMD: its list of what the compile read has no system headers.
const DROP: [(&str, bool); 7] = [("-c", false), ("-MD", false), ("-MP", false), ("-o", true), ("-MF", true), ("-MT", true), ("-MQ", true)];

/// Accepted, with the value in the same argument or in the next one.
const WITH_VALUE: &[&str] = &["-D", "-U", "-I", "-isystem", "-iquote", "-idirafter"];

/// Accepted exactly as written.
#[rustfmt::skip]
const EXACT: &[&str] = &[
    "-pthread", "-pipe", "-pedantic", "-pedantic-errors", "-ansi", "-w", "-nostdinc", "-nostdinc++",
    "-Qunused-arguments", "-fno-rounding-math", "-fno-trapping-math", "-fno-cxx-modules", "-fno-check-new", "-fno-cxx-exceptions", "-O", "-O0", "-O1", "-O2", "-O3", "-O4", "-Os", "-Oz", "-Og", "-Ofast", "-g", "-g0", "-g1", "-g2", "-g3", "-gline-tables-only", "-gcolumn-info",
];

/// Accepted with anything after them. -W is handled separately because of -Wp.
#[rustfmt::skip]
const PREFIX: &[&str] = &[
    "-std=", "--std=", "-stdlib=", "--stdlib=", "--target=", "--sysroot=", "-ggdb", "-gdwarf", "-gz",
    "-march=", "-mtune=", "-mcpu=", "-mabi=", "-mfpu=", "-mfpmath=", "-mfloat-abi=", "-mcmodel=", "-mtls-dialect=",
    "-mbranch-protection=", "-mprefer-vector-width=", "-mstack-alignment=",
];

/// Machine options: -mNAME or -mno-NAME, starting with one of these.
#[rustfmt::skip]
const MACHINE: &[&str] = &[
    "16", "32", "64", "x32", "sse", "ssse3", "avx", "fma", "f16c", "bmi", "lzcnt", "popcnt", "movbe", "aes", "vaes",
    "pclmul", "vpclmulqdq", "sha", "gfni", "adx", "rdrnd", "rdseed", "rdpid", "fsgsbase", "xsave", "fxsr", "mmx",
    "clflushopt", "clwb", "clzero", "cx16", "sahf", "prfchw", "pku", "shstk", "wbnoinvd", "mwaitx", "tbm", "xop",
    "lwp", "crc32", "rtm", "hle", "sgx", "kl", "widekl", "waitpkg", "amx", "ptwrite", "serialize", "enqcmd", "movdir",
    "cldemote", "uintr", "tsxldtrk", "hreset", "cmpccxadd", "raoint", "prefetchi", "usermsr", "red-zone", "omit-leaf-frame-pointer", "stackrealign", "fentry", "retpoline",
    "indirect-branch", "outline-atomics", "neon", "altivec", "vsx", "thumb", "arm", "tls-direct-seg-refs",
];

/// -fNAME or -fno-NAME. A name ending in "=" takes any value. rounding-math and
/// trapping-math are left out: even with a PCH built from the same flags, Clang loses them
/// in some functions, and the program calculates differently. So is sanitize=: other
/// headers in the PCH change the order of its tables.
#[rustfmt::skip]
const FEATURE: &[&str] = &[
    "PIC", "pic", "PIE", "pie", "plt", "visibility=", "visibility-inlines-hidden", "direct-access-external-data",
    "semantic-interposition", "gnu-unique", "common", "ident", "tls-model=", "exceptions", "rtti", "operator-names",
    "char8_t", "permissive", "sized-deallocation", "aligned-allocation", "aligned-new", "threadsafe-statics", "unwind-tables",
    "asynchronous-unwind-tables", "strict-aliasing", "strict-overflow", "strict-enums", "strict-vtable-pointers",
    "wrapv", "delete-null-pointer-checks", "omit-frame-pointer", "optimize-sibling-calls", "function-sections",
    "data-sections", "merge-all-constants", "unroll-loops", "vectorize", "slp-vectorize", "tree-vectorize",
    "inline", "inline-functions", "builtin", "signed-char", "unsigned-char", "short-enums", "ms-extensions",
    "fast-math", "math-errno", "finite-math-only", "associative-math", "reciprocal-math", "signed-zeros",
    "unsafe-math-optimizations", "fp-contract=",
    "excess-precision=", "stack-protector", "stack-protector-strong", "stack-protector-all",
    "stack-clash-protection", "cf-protection", "cf-protection=", "trivial-auto-var-init=", "zero-call-used-regs=",
    "strict-flex-arrays=", "hardened", "lto", "lto=", "fat-lto-objects", "whole-program-vtables", "split-lto-unit",
    "openmp", "openmp=", "openmp-simd", "template-depth=",
    "template-backtrace-limit=", "constexpr-depth=", "constexpr-steps=", "bracket-depth=", "error-limit=",
    "color-diagnostics", "diagnostics-color", "diagnostics-color=", "ansi-escape-codes", "caret-diagnostics",
    "diagnostics-show-option", "message-length=", "macro-prefix-map=", "file-prefix-map=", "debug-prefix-map=",
    "debug-types-section", "standalone-debug", "limit-debug-info", "relaxed-template-template-args",
];

const SOURCES: &[&str] = &[".cpp", ".cc", ".cxx", ".cp", ".c++", ".C", ".CPP", ".CXX", ".C++"];

/// A compile that may use a PCH.
pub struct Key<'a> {
    /// SHA-256 in hex.
    pub key: String,
    /// The one source file, as written in the command.
    pub source: &'a [u8],
    /// Where the compile lists the files that it read.
    pub deps: &'a [u8],
    /// The arguments that are part of the key, in order. A PCH for it must be built with
    /// exactly these.
    pub flags: Vec<&'a [u8]>,
}

/// Why a compile can't use a PCH, and the option that caused it.
#[derive(Debug, PartialEq)]
pub struct Refused<'a>(pub &'static str, pub Option<&'a [u8]>);

fn is_in(list: &[&str], s: &[u8]) -> bool {
    list.iter().any(|x| x.as_bytes() == s)
}

fn starts_with_any(list: &[&str], s: &[u8]) -> bool {
    list.iter().any(|x| s.starts_with(x.as_bytes()))
}

/// The last part of a path, as in `strrchr(path, '/')`.
pub fn base(path: &[u8]) -> &[u8] {
    path.rsplit(|&c| c == b'/').next().unwrap_or(path)
}

fn is_cxx_file(s: &[u8]) -> bool {
    let name = base(s);
    name.iter().rposition(|&c| c == b'.').is_some_and(|dot| is_in(SOURCES, &name[dot..]))
}

/// -Wp,A,B passes A and B on. Only macros are accepted there.
fn only_macros(list: &[u8]) -> bool {
    list.split(|&c| c == b',').all(|x| x.len() > 2 && (x.starts_with(b"-D") || x.starts_with(b"-U")))
}

/// Clang reads more options from FILE in @FILE, also where the @ starts an option's value.
fn names_option_file(a: &[u8]) -> bool {
    a.first() == Some(&b'@') || a.windows(2).any(|x| x == b"=@") || WITH_VALUE.iter().any(|o| a.strip_prefix(o.as_bytes()).is_some_and(|v| v.first() == Some(&b'@')))
}

fn is_accepted(a: &[u8]) -> bool {
    let value = a.iter().position(|&c| c == b'=').map(|i| &a[i..]);
    if value == Some(b"=help") && a.get(1) == Some(&b'm') {
        return false; // prints a list and compiles nothing
    }
    if is_in(EXACT, a) || starts_with_any(PREFIX, a) || starts_with_any(WITH_VALUE, a) {
        return true;
    }
    if let Some(list) = a.strip_prefix(b"-Wp,") {
        return only_macros(list);
    }
    if a.starts_with(b"-W") {
        return true;
    }
    if let Some(name) = a.strip_prefix(b"-mno-").or(a.strip_prefix(b"-m")) {
        return starts_with_any(MACHINE, name);
    }
    if let Some(name) = a.strip_prefix(b"-fno-").or(a.strip_prefix(b"-f")) {
        return FEATURE.iter().any(|f| if f.ends_with('=') { name.starts_with(f.as_bytes()) } else { name == f.as_bytes() });
    }
    false
}

/// `args[0]` must be hemocc++, with or without a path. `cwd` is the compile's real working
/// directory.
pub fn key<'a>(args: &[&'a [u8]], cwd: &[u8]) -> Result<Key<'a>, Refused<'a>> {
    let no = |why| Err(Refused(why, None));
    let env = |name: &str| std::env::var_os(name).map(OsString::into_vec);
    let is_set = |name| env(name).is_some_and(|v| !v.is_empty());

    if args.first().map(|a| base(a)) != Some(b"hemocc++") {
        return no("not called as hemocc++");
    }
    // It can add any option, including ones refused below.
    if is_set("CCC_OVERRIDE_OPTIONS") {
        return no("CCC_OVERRIDE_OPTIONS is set");
    }
    // The planner doesn't look for headers there.
    if is_set("CPATH") || is_set("CPLUS_INCLUDE_PATH") {
        return no("CPATH or CPLUS_INCLUDE_PATH is set");
    }
    if let Some(a) = args[1..].iter().find(|a| names_option_file(a)) {
        return Err(Refused("reads options from a file", Some(a)));
    }
    let mut s = Sha256::new();
    let mut add = |parts: &[&[u8]]| {
        parts.iter().for_each(|p| s.add(p));
        s.add(b"\0");
    };
    add(&[b"hemod-key-1"]);
    add(&[cwd]);
    for name in ENV {
        match env(name) {
            Some(v) => add(&[name.as_bytes(), b"=", &v]),
            None => add(&[name.as_bytes()]),
        }
    }

    let (mut compiles, mut lists) = (false, false);
    let (mut source, mut deps) = (None, None);
    let mut flags = Vec::with_capacity(args.len());
    let mut rest = args[1..].iter().copied();
    while let Some(a) = rest.next() {
        if let Some((name, has_value)) = DROP.iter().find(|d| d.0.as_bytes() == a) {
            compiles |= *name == "-c";
            lists |= *name == "-MD";
            if *has_value {
                let Some(value) = rest.next() else { return no("an option is missing its value") };
                if *name == "-MF" {
                    deps = Some(value);
                }
            }
        } else if a.first() != Some(&b'-') {
            if source.is_some() {
                return no("more than one input file");
            }
            if !is_cxx_file(a) {
                return no("not a C++ source file");
            }
            // The index and hemod-key's output are lines with tabs.
            if a.contains(&b'\t') || a.contains(&b'\n') {
                return no("a tab or line break in the file name");
            }
            source = Some(a);
        } else if !is_accepted(a) {
            return Err(Refused("has an option hemod doesn't know to be safe", Some(a)));
        } else {
            add(&[a]);
            flags.push(a);
            if is_in(WITH_VALUE, a) {
                let Some(value) = rest.next() else { return no("an option is missing its value") };
                add(&[value]);
                flags.push(value);
            }
        }
    }
    let (true, Some(source)) = (compiles, source) else { return no("not a plain compile to an object file") };
    // Without that list, no one could tell if it read what was compared.
    let (true, Some(deps)) = (lists, deps) else { return no("doesn't list what it reads, with -MD and -MF") };
    Ok(Key { key: s.hex(), source, deps, flags })
}
