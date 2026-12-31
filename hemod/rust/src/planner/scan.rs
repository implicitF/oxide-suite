//! Finds the directives in a source file that matter to a PCH.

use crate::sys::{find, find_byte};
use std::collections::HashSet;
use std::hash::{BuildHasherDefault, Hasher};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// `#include <NAME>`
    Angled,
    /// `#include "NAME"`
    Quoted,
    /// `#define NAME` or `#undef NAME`
    Macro,
    /// The `#define` of an include guard around the whole file.
    Guard,
    /// A name in an `#if`, `#ifdef` or similar.
    Test,
    /// A pragma that can change the code after it, such as `#pragma pack`.
    Pragma,
    /// Something the planner can't follow, such as `#include MACRO`.
    Odd,
}

/// One directive that matters to a PCH, in file order.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Item {
    pub kind: Kind,
    pub name: String,
    /// Not inside an `#if`, apart from the include guard.
    pub plain: bool,
    /// Inside `{ }`, such as `namespace x {` or `extern "C" {`.
    pub braced: bool,
}

/// A quick hash for the many words of a source file. The words aren't an attacker's.
#[derive(Default)]
pub struct WordHasher(u64);

impl Hasher for WordHasher {
    fn finish(&self) -> u64 {
        self.0 ^ self.0 >> 32
    }
    fn write(&mut self, bytes: &[u8]) {
        for part in bytes.chunks(8) {
            let mut b = [0; 8];
            b[..part.len()].copy_from_slice(part);
            self.0 = (self.0.rotate_left(5) ^ u64::from_le_bytes(b)).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
}

pub type Words = HashSet<String, BuildHasherDefault<WordHasher>>;

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn at(b: &[u8], i: usize) -> u8 {
    b.get(i).copied().unwrap_or(0)
}

/// Can this byte start something of interest?
fn is_special(c: u8) -> bool {
    matches!(c, b'#' | b'/' | b'"' | b'\'' | b'{' | b'}' | b'%')
}

fn is_blank(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | 11 | 12)
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 128
}

/// Length of a backslash and line break at `i`, or 0.
fn splice_len(b: &[u8], i: usize) -> usize {
    match (at(b, i), at(b, i + 1), at(b, i + 2)) {
        (b'\\', b'\n', _) => 2,
        (b'\\', b'\r', b'\n') => 3,
        _ => 0,
    }
}

/// Does a backslash join the line that ends at `nl` to the next one?
fn joined(b: &[u8], nl: usize) -> bool {
    let line = b[..nl].strip_suffix(b"\r").unwrap_or(&b[..nl]);
    line.ends_with(b"\\")
}

/// The line break that ends the line at `i`, after joining lines, or the end.
fn line_end(b: &[u8], mut i: usize) -> usize {
    while let Some(nl) = find_byte(b, i, b'\n') {
        if !joined(b, nl) {
            return nl;
        }
        i = nl + 1;
    }
    b.len()
}

/// Just past the block comment that starts at `i`.
fn comment_end(b: &[u8], i: usize) -> usize {
    find(b, i + 2, b"*/").map_or(b.len(), |e| e + 2)
}

/// Just past the string or character that starts at `i`. A bare line break ends it.
fn skip_quoted(b: &[u8], i: usize) -> usize {
    let mut p = i + 1;
    while p < b.len() {
        let c = b[p];
        if c == b[i] {
            return p + 1;
        }
        if c == b'\n' {
            return p;
        }
        p += match splice_len(b, p) {
            0 if c == b'\\' => 2,
            0 => 1,
            n => n,
        };
    }
    b.len()
}

/// Just past the raw string whose quote is at `i`.
fn skip_raw(b: &[u8], i: usize) -> usize {
    let Some(open) = find_byte(b, i + 1, b'(') else { return b.len() };
    let close = [b")", &b[i + 1..open], b"\""].concat();
    find(b, open + 1, &close).map_or(b.len(), |e| e + close.len())
}

/// Start of the word that ends at `i`.
fn word_start(b: &[u8], i: usize) -> usize {
    b[..i].iter().rposition(|&c| !is_word(c)).map_or(0, |p| p + 1)
}

/// End of the word at `i`.
fn word_end(b: &[u8], i: usize) -> usize {
    b[i..].iter().position(|&c| !is_word(c)).map_or(b.len(), |n| i + n)
}

/// Skips blanks, joined lines and block comments.
fn skip_gap(b: &[u8], mut i: usize) -> usize {
    while i < b.len() {
        let s = splice_len(b, i);
        if s > 0 {
            i += s;
        } else if is_blank(b[i]) {
            i += 1;
        } else if b[i] == b'/' && at(b, i + 1) == b'*' {
            i = comment_end(b, i);
        } else {
            break;
        }
    }
    i
}

/// End of a directive that starts at `i`: the line break, or the end.
fn directive_end(b: &[u8], mut i: usize) -> usize {
    while i < b.len() {
        let s = splice_len(b, i);
        match (b[i], at(b, i + 1)) {
            _ if s > 0 => i += s,
            (b'\n', _) => return i,
            (b'/', b'/') => return line_end(b, i),
            (b'/', b'*') => i = comment_end(b, i),
            (b'"' | b'\'', _) => i = skip_quoted(b, i),
            _ => i += 1,
        }
    }
    b.len()
}

/// Reads one `#include` argument.
fn include_item(b: &[u8], i: usize, plain: bool, braced: bool) -> Item {
    let (kind, close) = match at(b, i) {
        b'<' => (Kind::Angled, b'>'),
        b'"' => (Kind::Quoted, b'"'),
        _ => return Item { kind: Kind::Odd, name: String::new(), plain, braced },
    };
    let line = &b[i + 1..find_byte(b, i, b'\n').unwrap_or(b.len())];
    match line.iter().position(|&c| c == close).map(|n| &line[..n]) {
        // Names with these would need escapes in the planner's own files.
        Some(name) if !name.contains(&b'\\') && !name.contains(&b'"') => Item { kind, name: text(name), plain, braced },
        _ => Item { kind: Kind::Odd, name: String::new(), plain, braced },
    }
}

/// Pragmas that only affect messages, or only the statement after them.
fn is_harmless(pragma: &[u8]) -> bool {
    #[rustfmt::skip]
    const HARMLESS: &[&str] = &[
        "once", "GCC diagnostic", "clang diagnostic", "GCC system_header", "clang system_header", "GCC warning", "GCC error",
        "message", "mark", "region", "endregion", "omp", "GCC unroll", "GCC ivdep", "clang loop", "unroll", "nounroll",
    ];
    HARMLESS.iter().any(|p| pragma.starts_with(p.as_bytes()))
}

/// Does `_Pragma(` stand just before the quote at `i`?
fn is_pragma_operator(b: &[u8], i: usize) -> bool {
    let before = b[..i].iter().rposition(|&c| !(is_blank(c) || c == b'\n' || c == b'(' || is_word(c))).map_or(0, |p| p + 1);
    find(&b[..i], before, b"_Pragma").is_some()
}

/// Does Clang split this file into lines in a way that the scanner doesn't? It ends a line
/// at a lone CR, skips NUL bytes, and joins lines when blanks follow the backslash.
fn has_odd_lines(b: &[u8]) -> bool {
    if find_byte(b, 0, 0).is_some() {
        return true;
    }
    let mut i = 0;
    while let Some(p) = find_byte(b, i, b'\r') {
        i = p + 1;
        if at(b, i) != b'\n' {
            return true;
        }
    }
    i = 0;
    while let Some(p) = find_byte(b, i, b'\\') {
        i = p + 1;
        while matches!(at(b, i), b' ' | b'\t' | 11 | 12) {
            i += 1;
        }
        if i > p + 1 && matches!(at(b, i), b'\n' | b'\r') {
            return true;
        }
    }
    false
}

/// Every directive in a file that matters to a PCH.
pub fn scan(source: &str) -> Vec<Item> {
    let b = source.as_bytes();
    let mut items: Vec<Item> = Vec::new();
    let mut depths: Vec<i64> = Vec::new(); // of `#if`, for each item
    let mut push = |items: &mut Vec<Item>, item: Item, depth: i64| {
        items.push(item);
        depths.push(depth);
    };
    let of = |kind, name: &[u8], plain, braces: i64| Item { kind, name: text(name), plain, braced: braces > 0 };
    let (mut depth, mut braces) = (0i64, 0i64);
    let mut fresh = true; // nothing but blanks and comments on this line so far
    let mut count = 0; // directives so far
    let mut guard: &[u8] = b""; // from an `#ifndef NAME` that comes first
    let mut guard_item = None;
    let mut guard_open = false;
    let mut guarded = false; // the guard's `#endif` was the last thing in the file
    let mut i = if b.starts_with(b"\xef\xbb\xbf") { 3 } else { 0 }; // a byte order mark
    // Trigraphs for # and \. Old, and off in most modes, but they could hide a directive.
    if find(b, 0, b"??=").is_some() || find(b, 0, b"??/").is_some() || has_odd_lines(b) {
        push(&mut items, of(Kind::Odd, b"", true, 0), 0);
    }
    loop {
        // Up to the next byte of interest: does a new line start, or is there text?
        while i < b.len() && !is_special(b[i]) {
            let c = b[i];
            if c == b'\n' {
                fresh |= !joined(b, i);
            } else if !is_blank(c) && splice_len(b, i) == 0 {
                fresh = false;
                guarded = false;
            }
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        match (b[i], at(b, i + 1)) {
            (b'/', b'/') => i = line_end(b, i),
            (b'/', b'*') => i = comment_end(b, i),
            (b'%', next) => {
                if next == b':' && fresh {
                    push(&mut items, of(Kind::Odd, b"", true, 0), 0); // another way to write #
                }
                fresh = false;
                guarded = false;
                i += 1;
            }
            (b'#', _) if fresh => {
                let start = skip_gap(b, i + 1);
                let word = &b[start..word_end(b, start)];
                let rest = skip_gap(b, start + word.len());
                let arg = &b[rest..word_end(b, rest)];
                let plain = depth == 0;
                count += 1;
                guarded = false;
                let end = directive_end(b, rest);
                if word.starts_with(b"if") || word.starts_with(b"elif") {
                    let mut p = rest;
                    while p < end {
                        let stop = word_end(b, p);
                        if stop > p && !b[p].is_ascii_digit() {
                            push(&mut items, of(Kind::Test, &b[p..stop], plain, braces), depth);
                        }
                        p = stop.max(p + 1);
                    }
                }
                match word {
                    b"pragma" if !is_harmless(&b[rest..end.max(rest)]) => push(&mut items, of(Kind::Pragma, b"", plain, braces), depth),
                    b"if" | b"ifdef" | b"ifndef" => {
                        depth += 1;
                        if count == 1 && word == b"ifndef" {
                            guard = arg;
                            guard_open = true;
                        }
                    }
                    b"endif" => {
                        depth -= 1;
                        if depth == 0 && guard_open {
                            guard_open = false;
                            guarded = guard_item.is_some();
                        }
                    }
                    b"define" | b"undef" => {
                        if count == 2 && guard_open && word == b"define" && arg == guard {
                            guard_item = Some(items.len());
                        }
                        push(&mut items, of(Kind::Macro, arg, plain, braces), depth);
                    }
                    b"include" => push(&mut items, include_item(b, rest, plain, braces > 0), depth),
                    b"include_next" | b"import" => push(&mut items, of(Kind::Odd, b"", plain, braces), depth),
                    // `#ifndef A ... #else` isn't a guard.
                    _ if (word == b"else" || word.starts_with(b"elif")) && depth == 1 => guard_open = false,
                    _ => {}
                }
                i = end;
            }
            (c, _) => {
                fresh = false;
                guarded = false;
                let word = word_start(b, i);
                match c {
                    b'"' => {
                        if is_pragma_operator(b, i) {
                            push(&mut items, of(Kind::Pragma, b"", depth == 0, braces), depth);
                        }
                        let raw = i > word && b[i - 1] == b'R' && i - word <= 3;
                        i = if raw { skip_raw(b, i) } else { skip_quoted(b, i) };
                    }
                    // In 1'000 the quote is part of the number.
                    b'\'' if word < i && b[word].is_ascii_digit() => i += 1,
                    b'\'' => i = skip_quoted(b, i),
                    _ => {
                        braces += i64::from(c == b'{') - i64::from(c == b'}');
                        i += 1;
                    }
                }
            }
        }
    }
    if let (true, Some(g)) = (guarded, guard_item) {
        for (item, depth) in items.iter_mut().zip(&depths) {
            item.plain = *depth <= 1;
        }
        items[g].kind = Kind::Guard;
    }
    items
}

/// Does the source have one of these words? Comments and strings count too, which can only
/// leave out more than needed.
pub fn words_in<'a>(source: &'a str, wanted: &'a Words) -> impl Iterator<Item = &'a str> {
    let words = source.split(|c: char| c.is_ascii() && !is_word(c as u8));
    words.filter(|w| !w.is_empty() && wanted.contains(*w))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One word per item: a letter for the kind, "?" inside an `#if`, "{" inside braces, and
    /// the name.
    fn shown(source: &str) -> String {
        let one = |x: Item| {
            let kind = match x.kind {
                Kind::Angled => "A",
                Kind::Quoted => "Q",
                Kind::Macro => "M",
                Kind::Guard => "G",
                Kind::Odd => "O",
                Kind::Pragma => "P",
                Kind::Test => return None,
            };
            Some(format!("{kind}{}{}:{}", if x.plain { "" } else { "?" }, if x.braced { "{" } else { "" }, x.name))
        };
        scan(source).into_iter().filter_map(one).collect::<Vec<_>>().join(" ")
    }

    fn all_are(cases: &[(&str, &str)]) {
        for (source, expected) in cases {
            assert_eq!(shown(source), *expected, "{source:?}");
        }
    }

    #[test]
    fn includes_and_macros_in_order() {
        all_are(&[
            ("#include <a.h>\n#define X 1\n  #  include \"b.h\"\n#undef Y\n", "A:a.h M:X Q:b.h M:Y"),
            ("#define F(x) x\n#include <a>", "M:F A:a"),
        ]);
    }

    #[test]
    fn line_ends_and_joined_lines() {
        all_are(&[
            ("#include <a>\r\n#define X\r\n", "A:a M:X"),
            ("#inc\\\nlude <a>\n", ""),
            ("# \\\n include <a>\n#define \\\r\n X 1\n", "A:a M:X"),
            ("#define X \\\n#include <no>\n#include <a>\n", "M:X A:a"),
            ("// comment \\\n#include <no>\n#include <a>\n", "A:a"),
            ("// comment \\\r\n#include <no>\r\n#include <a>\r\n", "A:a"),
        ]);
    }

    #[test]
    fn comments_strings_and_numbers() {
        all_are(&[
            ("/* x */ #include <a>\n/*\n#include <no>\n*/\n#include /* y */ <b>\n", "A:a A:b"),
            ("int x; #include <no>\n", ""),
            ("#define X /* a\n b */ 1\n#include <a>\n", "M:X A:a"),
            ("int a; /* \n */ #include <no>\n#include <a>", "A:a"),
            ("auto s = \"/*\"; // \"\n#include <a>\n", "A:a"),
            ("#define X \"/*\"\n#define Y '\"' /* ' */\n#include <a> // see /*\n#include <b>\n", "M:X M:Y A:a A:b"),
            ("auto s = R\"x(\n#include <no>\n)\" \n)x\";\n#include <a>\n", "A:a"),
            ("auto s = u8R\"(\n#define A\n)\";", ""),
            ("int n = 1'000'000; char c = '\"';\n#include <a>\n", "A:a"),
            ("char q = '\\''; char h = '{';\n#include <a>\n", "A:a"),
        ]);
    }

    #[test]
    fn conditions_and_braces() {
        all_are(&[
            ("#ifdef X\n#include <a>\n#else\n#define Y\n#endif\n#include <b>\n", "A?:a M?:Y A:b"),
            ("#if 1\n#if 2\n#include <a>\n#endif\n#include <b>\n#endif\n#include <c>", "A?:a A?:b A:c"),
            ("extern \"C\" {\n#include <a>\n}\n#include <b>\n", "A{:a A:b"),
            ("namespace x { // }\n#include \"t.inc\"\n}\n", "Q{:t.inc"),
        ]);
    }

    #[test]
    fn include_guards() {
        let guarded = "// top\n#ifndef G_H\n#define G_H\n#include <a>\n#ifdef Z\n#include <b>\n#endif\n#endif // G_H\n";
        all_are(&[
            (guarded, "G:G_H A:a A?:b"),
            (&format!("{guarded}int x;\n"), "M?:G_H A?:a A?:b"),
            // Looks like a guard, but sets a macro that later headers see.
            ("#ifndef NDEBUG\n#define NDEBUG\n#endif\n#include <cassert>\n", "M?:NDEBUG A:cassert"),
            ("#ifndef NDEBUG\n#define NDEBUG\n#endif\nint x;\n", "M?:NDEBUG"),
            ("#ifndef A\n#define A\n#include <a>\n#else\n#include <b>\n#endif\n", "M?:A A?:a A?:b"),
            ("#ifndef A\n#define A\n#include <a>\n#elif B\n#include <b>\n#endif\n", "M?:A A?:a A?:b"),
            ("#ifndef A\n#include <a>\n#define A\n#endif\n", "A?:a M?:A"),
            ("#pragma once\n#include <a>\n", "A:a"),
        ]);
    }

    #[test]
    fn what_it_cannot_follow() {
        all_are(&[
            ("#include HEADER\n#include_next <a>\n#include <a\n", "O: O: O:"),
            ("#include <a\\b>\n#include <a\"b>\n#include <ab>\n", "O: O: A:ab"),
            // Other ways to write #.
            ("%:define A\n#include <a>\n", "O: A:a"),
            ("  /* */ %: include <a>\n", "O:"),
            ("int a = b %c; f(\"%:\"); x %:y\n#include <a>\n", "A:a"),
            ("??=define A\n#include <a>\n", "O: A:a"),
            ("// a ??/\n#include <a>\n", "O: A:a"),
            // A byte order mark.
            ("\u{feff}#define A\n#include <a>\n", "M:A A:a"),
            ("\u{feff}#ifndef G\n#define G\n#include <a>\n#endif\n", "G:G A:a"),
            // Line ends that Clang sees in another way.
            ("int a;\r#define A\n", "O:"),
            ("int a;\r\n#include <a>\r\n", "A:a"),
            ("#include <a>\r", "O: A:a"),
            ("\0#define A\n", "O:"),
            ("// x \\ \n#include <a>\n", "O: A:a"),
            ("// x \\\n#include <b>\n#include <a>\n", "A:a"),
            ("char *s = \"\\\\ \\t \";\n#include <a>\n", "A:a"),
        ]);
    }

    #[test]
    fn pragmas() {
        all_are(&[
            ("#pragma pack(1)\n#include <a>\n", "P: A:a"),
            ("#pragma once\n#pragma GCC diagnostic push\n# pragma  omp parallel\n#include <a>\n", "A:a"),
            ("#pragma clang optimize off\n#pragma GCC visibility push(hidden)\n", "P: P:"),
            ("_Pragma(\"pack(1)\")\n#include <a>\n", "P: A:a"),
            ("_Pragma (\n\"pack(1)\")\nf(\"x\");\n", "P:"),
        ]);
    }

    #[test]
    fn names_in_conditions() {
        let tested = |s: &str| scan(s).into_iter().filter(|x| x.kind == Kind::Test).map(|x| x.name).collect::<Vec<_>>().join(" ");
        assert_eq!(tested("#ifdef A\n#elif B(1) > 2L && !defined(C_1) // D\n#else E\n#endif F\n#ifndef G\n#endif\n"), "A B defined C_1 D G");
        assert_eq!(tested("#if A \\\n  || B\n#endif\n#define X A\nif (Y) {}\n"), "A B");
    }

    #[test]
    fn looking_for_words() {
        let wanted: Words = ["interface", "NDEBUG", "a", "é"].map(String::from).into_iter().collect();
        assert_eq!(words_in("struct interface_x; int interface; // xNDEBUG a1 2a xé", &wanted).collect::<Vec<_>>(), ["interface"]);
        assert_eq!(words_in("é(a)", &wanted).collect::<Vec<_>>(), ["é", "a"]);
    }

    #[test]
    fn any_piece_of_a_file() {
        let s = "#ifndef A\n#define A 'x'\n/* */ R\"y(\\)y\" _Pragma(\"z\") %: #if B // \\\r\n #endif\n#endif\\";
        for from in 0..s.len() {
            for to in from..=s.len() {
                scan(&s[from..to]); // must not panic
            }
        }
        all_are(&[("", ""), ("#", ""), ("#define", "M:"), ("#include", "O:"), ("#include \"", "O:"), ("#pragma", "P:"), ("'", ""), ("R\"", ""), ("/", ""), ("/*", "")]);
    }
}
