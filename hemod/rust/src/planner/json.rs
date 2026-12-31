//! Reads what `ninja -t compdb` prints: a list of objects with a few strings.

/// One entry of `ninja -t compdb`.
#[derive(Debug, PartialEq)]
pub struct Entry {
    pub directory: String,
    pub command: String,
    pub output: String,
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

/// Hands over one entry after another, because all of them can be over 100 MB. `None` if it
/// isn't such a list, or not all of it, which may only show after some entries.
pub fn entries(data: &[u8], mut each: impl FnMut(Entry)) -> Option<()> {
    let mut r = Reader { text: std::str::from_utf8(data).ok()?, at: 0 };
    r.list(b'[', b']', |r| {
        let [mut directory, mut command, mut output] = [None, None, None];
        r.list(b'{', b'}', |r| {
            let name = r.string()?;
            r.expect(b':')?;
            let place = match &*name {
                "directory" => &mut directory,
                "command" => &mut command,
                "output" => &mut output,
                _ => return r.skip(0),
            };
            place.replace(r.string()?).is_none().then_some(()) // twice would be odd
        })?;
        each(Entry { directory: directory?, command: command?, output: output? });
        Some(())
    })?;
    (r.next() == 0 && r.at == r.text.len()).then_some(())
}

impl Reader<'_> {
    fn byte(&self) -> u8 {
        self.text.as_bytes().get(self.at).copied().unwrap_or(0)
    }

    /// The next byte that isn't blank, or 0 at the end.
    fn next(&mut self) -> u8 {
        while matches!(self.byte(), b' ' | b'\t' | b'\n' | b'\r') {
            self.at += 1;
        }
        self.byte()
    }

    fn expect(&mut self, c: u8) -> Option<()> {
        let ok = self.next() == c;
        self.at += usize::from(ok);
        ok.then_some(())
    }

    fn list(&mut self, open: u8, close: u8, mut item: impl FnMut(&mut Self) -> Option<()>) -> Option<()> {
        self.expect(open)?;
        if self.next() == close {
            return self.expect(close);
        }
        loop {
            item(self)?;
            if self.next() == close {
                return self.expect(close);
            }
            self.expect(b',')?;
        }
    }

    fn string(&mut self) -> Option<String> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            let rest = &self.text[self.at..];
            let n = rest.bytes().position(|c| c == b'"' || c == b'\\' || c < b' ')?;
            out.push_str(&rest[..n]);
            self.at += n + 1;
            match rest.as_bytes()[n] {
                b'"' => return Some(out),
                b'\\' => {
                    let c = self.byte();
                    self.at += 1;
                    out.push(match c {
                        b'"' | b'\\' | b'/' => c.into(),
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => self.unicode()?,
                        _ => return None,
                    });
                }
                _ => return None, // a bare control character
            }
        }
    }

    fn four(&mut self) -> Option<u32> {
        let digits = self.text.get(self.at..self.at + 4)?;
        self.at += 4;
        digits.bytes().all(|c| c.is_ascii_hexdigit()).then(|| u32::from_str_radix(digits, 16).ok())?
    }

    /// What follows `\u`. Half a pair stands for no character.
    fn unicode(&mut self) -> Option<char> {
        let first = self.four()?;
        if (0xd800..0xdc00).contains(&first) && self.text[self.at..].starts_with("\\u") {
            let before = self.at;
            self.at += 2;
            let second = self.four()?;
            if (0xdc00..0xe000).contains(&second) {
                return char::from_u32(0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00));
            }
            self.at = before;
        }
        Some(char::from_u32(first).unwrap_or('\u{fffd}'))
    }

    /// Any value that isn't needed.
    fn skip(&mut self, depth: u32) -> Option<()> {
        match self.next() {
            _ if depth > 100 => None,
            b'"' => self.string().map(|_| ()),
            b'[' => self.list(b'[', b']', |r| r.skip(depth + 1)),
            b'{' => self.list(b'{', b'}', |r| {
                r.string()?;
                r.expect(b':')?;
                r.skip(depth + 1)
            }),
            _ => {
                let from = self.at;
                while self.byte().is_ascii_alphanumeric() || matches!(self.byte(), b'+' | b'-' | b'.') {
                    self.at += 1;
                }
                let word = &self.text[from..self.at];
                (matches!(word, "true" | "false" | "null") || word.parse::<f64>().is_ok_and(|_| !word.starts_with(['+', '.', 'i', 'n', 'N', 'I']))).then_some(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(text: &str) -> Option<Vec<Entry>> {
        let mut all = Vec::new();
        entries(text.as_bytes(), |e| all.push(e))?;
        Some(all)
    }

    fn commands(text: &str) -> Option<Vec<String>> {
        Some(all(text)?.into_iter().map(|e| e.command).collect())
    }

    #[test]
    fn what_ninja_prints() {
        let text = "[\n  {\n    \"directory\": \"/b\",\n    \"command\": \"c++ -DX=\\\"\\u0041\\n\\/\\ud83d\\ude00\\\"\",\n    \"file\": \"a.cpp\",\n    \"output\": \"a.o\"\n  }\n]\n";
        assert_eq!(all(text).unwrap(), [Entry { directory: "/b".into(), command: "c++ -DX=\"A\n/😀\"".into(), output: "a.o".into() }]);
        assert_eq!(all("[\n]\n").unwrap(), []);
    }

    #[test]
    fn odd_ones() {
        let one = |command: &str| commands(&format!("[{{\"directory\":\"d\",\"command\":{command},\"output\":\"o\"}}]"));
        assert_eq!(one("\"\\ud83d\"").unwrap(), ["\u{fffd}"]);
        assert_eq!(one("\"\\ud83d\\u0041\"").unwrap(), ["\u{fffd}A"]);
        for bad in ["1", "null", "\"a\tb\"", "\"\\x\"", "\"\\u12\"", "\"a", "\"a\",\"command\":\"b\""] {
            assert_eq!(one(bad), None, "{bad}");
        }
        assert_eq!(one("\"a\",\"x\":[1,{\"y\":null},-2.5e3,true]").unwrap(), ["a"]);
        for bad in ["", "null", "[]x", "[{}]", "[", "[{\"directory\":\"d\",\"command\":\"a\",\"output\":\"o\"},]"] {
            assert_eq!(commands(bad), None, "{bad}");
        }
    }
}
