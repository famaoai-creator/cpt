//! Where Rust source has comments, strings and char literals, found once for the tests that
//! read the core's code as text (tests/boundaries.rs).
#![allow(dead_code)]

/// `text` with every comment (line, doc, nested block) replaced by spaces and, unless
/// `keep_strings`, the contents of every string and char literal too (the quotes stay). Each
/// replaced character becomes as many spaces as it has bytes and line ends stay, so lines and
/// byte offsets are those of `text`.
///
/// Followed: escapes, raw strings (`r#"…"#`) and their `b`/`c` forms, byte and C strings,
/// raw identifiers (`r#fn`, not a string), char literals (`'{'`, `'\''`, `'\u{7b}'`, `b'x'`)
/// against lifetimes and labels (`'a`, `'static`).
pub fn blank(text: &str, keep_strings: bool) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    // Spaces in place of `c`, keeping line ends.
    let hide = |out: &mut String, c: char| {
        if c == '\n' || c == '\r' {
            out.push(c);
        } else {
            out.extend(std::iter::repeat_n(' ', c.len_utf8()));
        }
    };
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        // The identifier this character continues, back to its start.
        let word_start = (0..i).rev().take_while(|&j| ident(chars[j])).last().unwrap_or(i);
        let word: String = chars[word_start..i].iter().collect();
        if c == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                hide(&mut out, chars[i]);
                i += 1;
            }
        } else if c == '/' && next == Some('*') {
            let mut depth = 0;
            while i < chars.len() {
                if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    out.push_str("  ");
                    i += 2;
                } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    out.push_str("  ");
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    hide(&mut out, chars[i]);
                    i += 1;
                }
            }
        } else if c == 'r' && (word.is_empty() || word == "b" || word == "c") && matches!(next, Some('"' | '#')) {
            // `r"`, `r#"`: a raw string. `r#name`: a raw identifier, plain code.
            let hashes = chars[i + 1..].iter().take_while(|&&h| h == '#').count();
            if chars.get(i + 1 + hashes) != Some(&'"') {
                out.push(c);
                i += 1;
                continue;
            }
            let open = 2 + hashes;
            out.extend(chars[i..i + open].iter());
            i += open;
            let closes = |j: usize| chars.get(j) == Some(&'"') && (1..=hashes).all(|k| chars.get(j + k) == Some(&'#'));
            while i < chars.len() && !closes(i) {
                if keep_strings {
                    out.push(chars[i]);
                } else {
                    hide(&mut out, chars[i]);
                }
                i += 1;
            }
            let close = (1 + hashes).min(chars.len() - i);
            out.extend(chars[i..i + close].iter());
            i += close;
        } else if c == '"' {
            out.push(c);
            i += 1;
            i = literal(&chars, i, '"', keep_strings, &mut out, &hide);
        } else if c == '\'' {
            // A char literal is `'\…'` or one character and a quote; anything else (`'a`,
            // `'static`) is a lifetime or a label.
            let char_literal = next == Some('\\') || (next.is_some() && chars.get(i + 2) == Some(&'\''));
            out.push(c);
            i += 1;
            if char_literal {
                i = literal(&chars, i, '\'', keep_strings, &mut out, &hide);
            }
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// Copies (or hides) a quoted literal's contents from `i` to its closing `quote`, which is
/// kept; returns the index after it.
fn literal(chars: &[char], mut i: usize, quote: char, keep: bool, out: &mut String, hide: &dyn Fn(&mut String, char)) -> usize {
    let put = |out: &mut String, c: char| if keep { out.push(c) } else { hide(out, c) };
    while i < chars.len() {
        let c = chars[i];
        if c == quote {
            out.push(c);
            return i + 1;
        }
        put(out, c);
        if c == '\\' {
            if let Some(&e) = chars.get(i + 1) {
                put(out, e);
            }
            i += 1;
        }
        i += 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::blank;

    fn code(text: &str) -> String {
        blank(text, false)
    }

    #[test]
    fn the_output_keeps_the_lines_and_the_byte_length() {
        let text = "let s = \"é{\n}\"; // ü }\n/* ✓\n */ x";
        for keep in [false, true] {
            let b = blank(text, keep);
            assert_eq!(b.len(), text.len());
            assert_eq!(b.lines().count(), text.lines().count());
        }
        assert_eq!(code(text), "let s = \"   \n \";        \n      \n    x");
    }

    #[test]
    fn comments_go_and_strings_stay_when_asked() {
        assert_eq!(blank(r#"a("//x") // y"#, true), r#"a("//x")     "#);
        assert_eq!(blank(r#"a("//x") // y"#, false), r#"a("   ")     "#);
        assert_eq!(code("/// doc {\n//! inner }\nf"), "         \n           \nf");
        assert_eq!(code("a /* \" */ b"), "a         b", "a quote inside a block comment opens nothing");
    }

    #[test]
    fn block_comments_nest() {
        assert_eq!(code("a /* x /* { */ } */ b"), "a                   b");
        assert_eq!(code("a /** doc */ b /*! x */ c"), "a            b          c");
        assert_eq!(code("/* /* */ */ {"), "            {");
    }

    #[test]
    fn escapes_do_not_end_a_string() {
        assert_eq!(code(r#"x("\"{", "\\") {"#), r#"x("   ", "  ") {"#);
        assert_eq!(code("\"a\\\nb\" }"), "\"  \n \" }");
    }

    #[test]
    fn raw_strings_and_raw_identifiers() {
        assert_eq!(code(r##"r#"{"a":"}"#; {"##), r##"r#"       "#; {"##);
        assert_eq!(code(r###"r##"a"#}"##"###), r###"r##"    "##"###, "a quote and fewer hashes stay inside");
        assert_eq!(code(r#"r"\" {"#), r#"r" " {"#, "a raw string has no escapes");
        assert_eq!(code("r#fn r#match { }"), "r#fn r#match { }");
        assert_eq!(code(r##"let r#type = r#"}"#;"##), r##"let r#type = r#" "#;"##);
    }

    #[test]
    fn byte_and_c_strings() {
        assert_eq!(code(r#"b"{" c"}" "#), r#"b" " c" " "#);
        assert_eq!(code(r##"br#"{"# cr#"}"# bar"##), r##"br#" "# cr#" "# bar"##);
        assert_eq!(code("b'{' b'\\'' {"), "b' ' b'  ' {");
    }

    #[test]
    fn chars_and_lifetimes() {
        assert_eq!(code("'{' '}' '\\'' '\\u{7b}' {"), "' ' ' ' '  ' '      ' {");
        assert_eq!(code("fn f<'a>(x: &'a str) -> &'static str { x }"), "fn f<'a>(x: &'a str) -> &'static str { x }");
        assert_eq!(code("'outer: loop { break 'outer; }"), "'outer: loop { break 'outer; }");
        assert_eq!(code("impl<'a> X<'a> { fn c() -> char { '}' } }"), "impl<'a> X<'a> { fn c() -> char { ' ' } }");
        assert_eq!(code("let c: char = 'a'; let r: &'a str;"), "let c: char = ' '; let r: &'a str;");
        assert_eq!(blank("'{'", true), "'{'");
    }

    #[test]
    fn a_double_slash_inside_a_string_is_not_a_comment() {
        assert_eq!(blank(r#"let u = "http://x"; f() // g"#, true), r#"let u = "http://x"; f()     "#);
    }
}
