//! Build-in filters

use std::fmt;
use std::ptr;

use super::escape::{escaped_entity_len, find_byte};
use super::render::render_or_discard;
use super::{Buffer, Render, RenderError};

/// Helper struct for 'display' filter
pub struct Display<'a, T: ?Sized>(&'a T);

impl<'a, T: fmt::Display + ?Sized> Render for Display<'a, T> {
    fn render(&self, b: &mut Buffer) -> Result<(), RenderError> {
        use fmt::Write;

        write!(b, "{}", self.0).map_err(|e| RenderError::from(e))
    }
}

/// render using `std::fmt::Display` trait
///
/// # Examples
///
/// ```text
/// filename: <%= filename.display() | disp %>
/// ```
#[inline]
pub fn disp<T: fmt::Display + ?Sized>(expr: &'_ T) -> Display<'_, T> {
    Display(expr)
}

/// Helper struct for 'dbg' filter
pub struct Debug<'a, T: ?Sized>(&'a T);

impl<'a, T: fmt::Debug + ?Sized> Render for Debug<'a, T> {
    fn render(&self, b: &mut Buffer) -> Result<(), RenderError> {
        use fmt::Write;

        write!(b, "{:?}", self.0).map_err(|e| RenderError::from(e))
    }
}

/// render using `std::fmt::Debug` trait
///
/// # Examples
///
/// The following examples produce exactly same results, but former is a bit faster
///
/// ```text
/// table content: <%= table | dbg %>
/// ```
///
/// ```text
/// table content: <%= format!("{:?}", table) %>
/// ```
#[inline]
pub fn dbg<T: fmt::Debug + ?Sized>(expr: &'_ T) -> Debug<'_, T> {
    Debug(expr)
}

/// Helper struct for 'upper' filter
pub struct Upper<'a, T: ?Sized>(&'a T);

impl<'a, T: Render + ?Sized> Render for Upper<'a, T> {
    fn render(&self, b: &mut Buffer) -> Result<(), RenderError> {
        let old_len = b.len();
        self.0.render(b)?;

        let content = b.as_str().get(old_len..).ok_or(RenderError::BufSize)?;
        if content.is_ascii() {
            // SAFETY: ASCII case conversion keeps the contents valid UTF-8
            unsafe { rendered_bytes_mut(b, old_len) }.make_ascii_uppercase();
        } else {
            let s = content.to_uppercase();
            unsafe { b._set_len(old_len) };
            b.push_str(&s);
        }
        Ok(())
    }

    fn render_escaped(&self, b: &mut Buffer) -> Result<(), RenderError> {
        let old_len = b.len();
        render_or_discard(b, |b| self.0.render_escaped(b))?;

        let content = b.as_str().get(old_len..).ok_or(RenderError::BufSize)?;
        if content.is_ascii() {
            // SAFETY: ASCII case conversion keeps the contents valid UTF-8
            convert_escaped_ascii(
                unsafe { rendered_bytes_mut(b, old_len) },
                <[u8]>::make_ascii_uppercase,
            );
        } else {
            let s = content.to_owned();
            unsafe { b._set_len(old_len) };
            uppercase_escaped(&s, b);
        }
        Ok(())
    }
}

/// Returns the contents rendered into `b` since `start` as mutable bytes
///
/// # Safety
///
/// - `start` must be less than or equal to `b.len()`
/// - The caller must keep the bytes valid UTF-8
unsafe fn rendered_bytes_mut(b: &mut Buffer, start: usize) -> &mut [u8] {
    debug_assert!(start <= b.len());
    unsafe { std::slice::from_raw_parts_mut(b.as_mut_ptr().add(start), b.len() - start) }
}

/// Applies `convert` to escaped ASCII contents in place, leaving the escape
/// sequences emitted by sailfish untouched
fn convert_escaped_ascii(mut bytes: &mut [u8], convert: impl Fn(&mut [u8])) {
    while let Some(amp) = find_byte(bytes, |c| c == b'&') {
        let (head, tail) = bytes.split_at_mut(amp);
        convert(head);
        let skip = escaped_entity_len(tail).unwrap_or(1);
        bytes = &mut tail[skip..];
    }
    convert(bytes);
}

fn uppercase_escaped(s: &str, b: &mut Buffer) {
    b.reserve(s.len());

    let bytes = s.as_bytes();
    let mut start = 0;
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] != b'&' {
            i += 1;
            continue;
        }

        push_uppercase(&s[start..i], b);

        if let Some(len) = escaped_entity_len(&bytes[i..]) {
            b.push_str(&s[i..i + len]);
            i += len;
        } else {
            b.push('&');
            i += 1;
        }

        start = i;
    }

    push_uppercase(&s[start..], b);
}

fn push_uppercase(s: &str, b: &mut Buffer) {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii() {
                i += 1;
            }
            let chunk = &bytes[start..i];
            b.reserve(chunk.len());
            unsafe {
                let dst = b.as_mut_ptr().add(b.len());
                for (offset, &byte) in chunk.iter().enumerate() {
                    *dst.add(offset) = if byte.is_ascii_lowercase() {
                        byte - 32
                    } else {
                        byte
                    };
                }
                b.advance(chunk.len());
            }
        } else if let Some(c) = s[i..].chars().next() {
            for c in c.to_uppercase() {
                b.push(c);
            }
            i += c.len_utf8();
        } else {
            break;
        }
    }
}

fn push_lowercase(s: &str, b: &mut Buffer) {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii() {
                i += 1;
            }
            let chunk = &bytes[start..i];
            b.reserve(chunk.len());
            unsafe {
                let dst = b.as_mut_ptr().add(b.len());
                for (offset, &byte) in chunk.iter().enumerate() {
                    *dst.add(offset) = if byte.is_ascii_uppercase() {
                        byte + 32
                    } else {
                        byte
                    };
                }
                b.advance(chunk.len());
            }
        } else if let Some(c) = s[i..].chars().next() {
            for c in c.to_lowercase() {
                b.push(c);
            }
            i += c.len_utf8();
        } else {
            break;
        }
    }
}

fn lowercase_escaped(s: &str, b: &mut Buffer) {
    b.reserve(s.len());

    let bytes = s.as_bytes();
    let mut start = 0;
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] != b'&' {
            i += 1;
            continue;
        }

        push_lowercase(&s[start..i], b);

        if let Some(len) = escaped_entity_len(&bytes[i..]) {
            b.push_str(&s[i..i + len]);
            i += len;
        } else {
            b.push('&');
            i += 1;
        }

        start = i;
    }

    push_lowercase(&s[start..], b);
}

/// convert the rendered contents to uppercase
///
/// # Examples
///
/// ```text
/// <%= "tschüß" | upper %>
/// ```
///
/// result:
///
/// ```text
/// TSCHÜSS
/// ```
#[inline]
pub fn upper<T: Render + ?Sized>(expr: &'_ T) -> Upper<'_, T> {
    Upper(expr)
}

/// Helper struct for 'lower' filter
pub struct Lower<'a, T: ?Sized>(&'a T);

impl<'a, T: Render + ?Sized> Render for Lower<'a, T> {
    fn render(&self, b: &mut Buffer) -> Result<(), RenderError> {
        let old_len = b.len();
        self.0.render(b)?;

        let content = b.as_str().get(old_len..).ok_or(RenderError::BufSize)?;
        if content.is_ascii() {
            // SAFETY: ASCII case conversion keeps the contents valid UTF-8
            unsafe { rendered_bytes_mut(b, old_len) }.make_ascii_lowercase();
        } else {
            let s = content.to_lowercase();
            unsafe { b._set_len(old_len) };
            b.push_str(&s);
        }
        Ok(())
    }

    fn render_escaped(&self, b: &mut Buffer) -> Result<(), RenderError> {
        let old_len = b.len();
        render_or_discard(b, |b| self.0.render_escaped(b))?;

        let content = b.as_str().get(old_len..).ok_or(RenderError::BufSize)?;
        if content.is_ascii() {
            // SAFETY: ASCII case conversion keeps the contents valid UTF-8
            convert_escaped_ascii(
                unsafe { rendered_bytes_mut(b, old_len) },
                <[u8]>::make_ascii_lowercase,
            );
        } else {
            let s = content.to_owned();
            unsafe { b._set_len(old_len) };
            lowercase_escaped(&s, b);
        }
        Ok(())
    }
}

/// convert the rendered contents to lowercase
///
/// # Examples
///
/// ```text
/// <%= "ὈΔΥΣΣΕΎΣ" | lower %>
/// ```
///
/// result:
///
/// ```text
/// ὀδυσσεύς
/// ```
#[inline]
pub fn lower<T: Render + ?Sized>(expr: &'_ T) -> Lower<'_, T> {
    Lower(expr)
}

/// Helper struct for 'trim' filter
pub struct Trim<'a, T: ?Sized>(&'a T);

impl<'a, T: Render + ?Sized> Render for Trim<'a, T> {
    #[inline]
    fn render(&self, b: &mut Buffer) -> Result<(), RenderError> {
        let old_len = b.len();
        self.0.render(b)?;
        trim_impl(b, old_len)
    }

    #[inline]
    fn render_escaped(&self, b: &mut Buffer) -> Result<(), RenderError> {
        let old_len = b.len();
        self.0.render_escaped(b)?;
        trim_impl(b, old_len)
    }
}

fn trim_impl(b: &mut Buffer, old_len: usize) -> Result<(), RenderError> {
    let new_contents = b.as_str().get(old_len..).ok_or(RenderError::BufSize)?;

    let trimmed = new_contents.trim();
    let trimmed_len = trimmed.len();

    if new_contents.len() != trimmed_len {
        // performs inplace trimming

        if new_contents.as_ptr() != trimmed.as_ptr() {
            debug_assert!(new_contents.as_ptr() < trimmed.as_ptr());
            let offset = trimmed.as_ptr() as usize - new_contents.as_ptr() as usize;
            unsafe {
                ptr::copy(
                    b.as_mut_ptr().add(old_len + offset),
                    b.as_mut_ptr().add(old_len),
                    trimmed_len,
                );
            }
        }

        debug_assert!(b.capacity() >= old_len + trimmed_len);

        // SAFETY: `new_contents.len() = b.len() - old_len` and
        // `trimmed_len < new_contents.len()`, so `old_len + trimmed_len < b.len()`.
        unsafe {
            b._set_len(old_len + trimmed_len);
        }
    }

    Ok(())
}

/// Remove leading and trailing writespaces from rendered results
///
/// # Examples
///
/// ```text
/// <%= " Hello world\n" | trim %>
/// ```
///
/// result:
///
/// ```text
/// Hello world
/// ```
#[inline]
pub fn trim<T: Render + ?Sized>(expr: &'_ T) -> Trim<'_, T> {
    Trim(expr)
}

/// Helper struct for 'truncate' filter
pub struct Truncate<'a, T: ?Sized>(&'a T, usize);

impl<'a, T: Render + ?Sized> Render for Truncate<'a, T> {
    #[inline]
    fn render(&self, b: &mut Buffer) -> Result<(), RenderError> {
        let old_len = b.len();
        self.0.render(b)?;

        let content = b.as_str().get(old_len..).ok_or(RenderError::BufSize)?;
        if let Some((idx, _)) = content.char_indices().nth(self.1) {
            truncate_impl(b, old_len + idx);
        }
        Ok(())
    }

    #[inline]
    fn render_escaped(&self, b: &mut Buffer) -> Result<(), RenderError> {
        let old_len = b.len();
        self.0.render_escaped(b)?;

        let content = b.as_str().get(old_len..).ok_or(RenderError::BufSize)?;
        if let Some(idx) = nth_escaped_char(content, self.1) {
            truncate_impl(b, old_len + idx);
        }
        Ok(())
    }
}

/// Returns the byte offset of the `n`th character of escaped contents, counting
/// each escape sequence emitted by sailfish as the one character it stands for
fn nth_escaped_char(s: &str, n: usize) -> Option<usize> {
    let mut idx = 0;
    for _ in 0..n {
        let rest = &s[idx..];
        idx += match rest.chars().next()? {
            '&' => escaped_entity_len(rest.as_bytes()).unwrap_or(1),
            c => c.len_utf8(),
        };
    }
    (idx < s.len()).then_some(idx)
}

fn truncate_impl(b: &mut Buffer, new_len: usize) {
    debug_assert!(b.as_str().is_char_boundary(new_len));
    unsafe { b._set_len(new_len) };
    b.push_str("...");
}

/// Limit length of rendered contents, appends '...' if truncated
///
/// In escaped contents, an escape sequence such as `&lt;` counts as one character.
///
/// # Examples
///
/// The following example renders the first 20 characters of `message`
///
/// ```test
/// <%= "Hello, world!" | truncate(5) %>
/// ```
///
/// result:
///
/// ```text
/// Hello...
/// ```
#[inline]
pub fn truncate<T: Render + ?Sized>(expr: &'_ T, limit: usize) -> Truncate<'_, T> {
    Truncate(expr, limit)
}

cfg_json! {
    const fn build_json_lut() -> [u8; 256] {
        let mut table = [0u8; 256];
        table[b'<' as usize] = 1;
        table[b'>' as usize] = 2;
        table[b'&' as usize] = 3;
        table[b'\'' as usize] = 4;
        table[0xE2] = 5;
        table
    }

    static JSON_LUT: [u8; 256] = build_json_lut();
    const JSON_REPL: [&str; 4] = ["\\u003c", "\\u003e", "\\u0026", "\\u0027"];

    fn escape_json(s: &str, b: &mut Buffer) {
        b.reserve(s.len());
        let bytes = s.as_bytes();
        let mut start = 0;
        let mut i = 0;
        while i < bytes.len() {
            let tag = JSON_LUT[bytes[i] as usize];
            if tag == 0 {
                i += 1;
                continue;
            }
            if tag == 5 {
                if i + 2 < bytes.len()
                    && bytes[i + 1] == 0x80
                    && (bytes[i + 2] == 0xA8 || bytes[i + 2] == 0xA9)
                {
                    if i > start {
                        b.push_str(&s[start..i]);
                    }
                    b.push_str(if bytes[i + 2] == 0xA8 {
                        "\\u2028"
                    } else {
                        "\\u2029"
                    });
                    i += 3;
                    start = i;
                } else {
                    i += 1;
                }
                continue;
            }
            if i > start {
                b.push_str(&s[start..i]);
            }
            b.push_str(JSON_REPL[tag as usize - 1]);
            i += 1;
            start = i;
        }
        if start < s.len() {
            b.push_str(&s[start..]);
        }
    }

    /// Helper struct for 'json' filter
    pub struct Json<'a, T: ?Sized>(&'a T);

    impl<'a, T: serde::Serialize + ?Sized> Render for Json<'a, T> {
        #[inline]
        fn render(&self, b: &mut Buffer) -> Result<(), RenderError> {
            struct Writer<'a>(&'a mut Buffer);

            impl<'a> std::io::Write for Writer<'a> {
                #[inline]
                fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                    let buf = unsafe { std::str::from_utf8_unchecked(buf) };
                    escape_json(buf, self.0);
                    Ok(buf.len())
                }

                #[inline]
                fn write_all(&mut self, buf: &[u8]) -> std::io::Result<()> {
                    self.write(buf).map(|_| {})
                }

                #[inline]
                fn flush(&mut self) -> std::io::Result<()> {
                    Ok(())
                }
            }

            serde_json::to_writer(Writer(b), self.0)
                .map_err(|e| RenderError::new(&e.to_string()))
        }

        #[inline]
        fn render_escaped(&self, b: &mut Buffer) -> Result<(), RenderError> {
            use super::escape::escape_to_buf;

            struct Writer<'a>(&'a mut Buffer);

            impl<'a> std::io::Write for Writer<'a> {
                #[inline]
                fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                    let buf = unsafe { std::str::from_utf8_unchecked(buf) };
                    escape_to_buf(buf, self.0);
                    Ok(buf.len())
                }

                #[inline]
                fn write_all(&mut self, buf: &[u8]) -> std::io::Result<()> {
                    self.write(buf).map(|_| {})
                }

                #[inline]
                fn flush(&mut self) -> std::io::Result<()> {
                    Ok(())
                }
            }

            serde_json::to_writer(Writer(b), self.0)
                .map_err(|e| RenderError::new(&e.to_string()))
        }
    }

    /// Serialize the given data structure as JSON into the buffer
    ///
    /// With `<%- value | json %>`, `<`, `>`, `&`, `'`, U+2028, and U+2029 are
    /// written as JSON Unicode escapes. The output can be embedded directly as
    /// a value in a `<script>` element without adding quotes around it.
    /// Use `<%= value | json %>` inside double-quoted HTML attributes instead.
    /// Serialization errors may leave partial output in the destination buffer.
    ///
    /// # Examples
    ///
    /// ```text
    /// {
    ///     "name": "JSON example",
    ///     "data": <%- data | json %>
    /// }
    /// ```
    #[inline]
    pub fn json<T: serde::Serialize + ?Sized>(expr: &'_ T) -> Json<'_, T> {
        Json(expr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_render<T: Render>(expr: &T, expected: &str) {
        let mut buf = Buffer::new();
        Render::render(expr, &mut buf).unwrap();
        assert_eq!(buf.as_str(), expected);
    }

    fn assert_render_escaped<T: Render>(expr: &T, expected: &str) {
        let mut buf = Buffer::new();
        Render::render_escaped(expr, &mut buf).unwrap();
        assert_eq!(buf.as_str(), expected);
    }

    #[test]
    fn test_lower() {
        assert_render(&lower(""), "");
        assert_render_escaped(&lower(""), "");

        assert_render(&lower("lorem ipsum"), "lorem ipsum");
        assert_render(&lower("LOREM IPSUM"), "lorem ipsum");

        assert_render_escaped(&lower("hElLo, WOrLd!"), "hello, world!");
        assert_render_escaped(&lower("&COPY;"), "&amp;copy;");

        assert_render_escaped(&lower("<h1>TITLE</h1>"), "&lt;h1&gt;title&lt;/h1&gt;");
        assert_render_escaped(&lower("<<&\"\">>"), "&lt;&lt;&amp;&quot;&quot;&gt;&gt;");
        assert_render_escaped(&lower("&"), "&amp;");
        assert_render_escaped(&lower("ABC&\"'<>"), "abc&amp;&quot;&#039;&lt;&gt;");

        // non-ascii
        assert_render(&lower("aBcＡｂｃ"), "abcａｂｃ");
        assert_render(&lower("ὈΔΥΣΣΕΎΣ"), "ὀδυσσεύς");
        assert_render(&lower("Tschüß"), "tschüß");
        assert_render_escaped(&lower("Tschüß"), "tschüß");
    }

    #[test]
    fn test_upper() {
        assert_render(&upper(""), "");
        assert_render_escaped(&upper(""), "");

        assert_render(&upper("lorem ipsum"), "LOREM IPSUM");
        assert_render(&upper("LOREM IPSUM"), "LOREM IPSUM");

        assert_render(&upper("hElLo, WOrLd!"), "HELLO, WORLD!");
        assert_render(&upper("hElLo, WOrLd!"), "HELLO, WORLD!");

        assert_render_escaped(&upper("hElLo, WOrLd!"), "HELLO, WORLD!");
        assert_render_escaped(&upper("&"), "&amp;");
        assert_render_escaped(&upper("<h1>TITLE</h1>"), "&lt;H1&gt;TITLE&lt;/H1&gt;");
        assert_render_escaped(
            &upper("<<&\"'\">>"),
            "&lt;&lt;&amp;&quot;&#039;&quot;&gt;&gt;",
        );
        assert_render_escaped(&upper("&copy;"), "&amp;COPY;");

        // non-ascii
        assert_render(&upper("aBcＡｂｃ"), "ABCＡＢＣ");
        assert_render(&upper("tschüß"), "TSCHÜSS");
        assert_render_escaped(&upper("tschüß"), "TSCHÜSS");
    }

    struct FailingRender;

    impl Render for FailingRender {
        fn render(&self, b: &mut Buffer) -> Result<(), RenderError> {
            b.push_str("raw");
            Ok(())
        }

        fn render_escaped(&self, b: &mut Buffer) -> Result<(), RenderError> {
            b.push_str("<partial>");
            Err(RenderError::new("render failed"))
        }
    }

    struct CustomEscapedRender;

    impl Render for CustomEscapedRender {
        fn render(&self, b: &mut Buffer) -> Result<(), RenderError> {
            b.push_str("raw");
            Ok(())
        }

        fn render_escaped(&self, b: &mut Buffer) -> Result<(), RenderError> {
            b.push_str("escaped &copy; &amp;copy; &bad &#039x;");
            Ok(())
        }
    }

    #[test]
    fn test_upper_preserves_escaped_rendering() {
        assert_render_escaped(
            &upper(&CustomEscapedRender),
            "ESCAPED &COPY; &amp;COPY; &BAD &#039X;",
        );
    }

    #[test]
    fn test_upper_render_error_keeps_destination_unchanged() {
        let mut buf = Buffer::new();
        buf.push_str("prefix");

        let result = upper(&FailingRender).render_escaped(&mut buf);

        assert!(result.is_err());
        assert_eq!(buf.as_str(), "prefix");
    }

    #[test]
    fn test_lower_preserves_escaped_rendering() {
        assert_render_escaped(
            &lower(&CustomEscapedRender),
            "escaped &copy; &amp;copy; &bad &#039x;",
        );
    }

    #[test]
    fn test_lower_render_error_keeps_destination_unchanged() {
        let mut buf = Buffer::new();
        buf.push_str("prefix");

        let result = lower(&FailingRender).render_escaped(&mut buf);

        assert!(result.is_err());
        assert_eq!(buf.as_str(), "prefix");
    }

    #[test]
    fn test_case_filters_append_to_existing_buffer() {
        let mut buf = Buffer::new();
        buf.push_str("prefix:");
        upper("ab").render_escaped(&mut buf).unwrap();
        assert_eq!(buf.as_str(), "prefix:AB");

        let mut buf = Buffer::new();
        buf.push_str("prefix:");
        lower("AB").render_escaped(&mut buf).unwrap();
        assert_eq!(buf.as_str(), "prefix:ab");
    }

    #[test]
    fn test_trim() {
        assert_render(&trim(""), "");
        assert_render_escaped(&trim(""), "");

        assert_render(&trim("\n \t\r\x0C"), "");

        assert_render(&trim("hello world!"), "hello world!");
        assert_render(&trim("hello world!\n"), "hello world!");
        assert_render(&trim("\thello world!"), "hello world!");
        assert_render(&trim("\thello world!\r\n"), "hello world!");

        assert_render_escaped(&trim(" <html>  "), "&lt;html&gt;");
        assert_render_escaped(&lower("<<&\"\">>"), "&lt;&lt;&amp;&quot;&quot;&gt;&gt;");

        // non-ascii whitespace
        assert_render(&trim("\u{A0}空白\u{3000}\u{205F}"), "空白");
    }

    #[test]
    fn test_truncate() {
        assert_render(&truncate("", 0), "");
        assert_render(&truncate("", 5), "");

        assert_render(&truncate("apple ", 0), "...");
        assert_render(&truncate("apple ", 1), "a...");
        assert_render(&truncate("apple ", 2), "ap...");
        assert_render(&truncate("apple ", 3), "app...");
        assert_render(&truncate("apple ", 4), "appl...");
        assert_render(&truncate("apple ", 5), "apple...");
        assert_render(&truncate("apple ", 6), "apple ");
        assert_render(&truncate("apple ", 7), "apple ");

        assert_render(&truncate(&std::f64::consts::PI, 10), "3.14159265...");
        assert_render(&truncate(&std::f64::consts::PI, 20), "3.141592653589793");

        // an escape sequence counts as one character and is never cut
        assert_render_escaped(&truncate("foo<br>bar", 3), "foo...");
        assert_render_escaped(&truncate("foo<br>bar", 4), "foo&lt;...");
        assert_render_escaped(&truncate("foo<br>bar", 6), "foo&lt;br...");
        assert_render_escaped(&truncate("foo<br>bar", 7), "foo&lt;br&gt;...");
        assert_render_escaped(&truncate("foo<br>bar", 10), "foo&lt;br&gt;bar");
        assert_render_escaped(&truncate("foo<br>bar", 20), "foo&lt;br&gt;bar");
        assert_render_escaped(&truncate("\"&'<>", 0), "...");
        assert_render_escaped(&truncate("\"&'<>", 3), "&quot;&amp;&#039;...");
        assert_render_escaped(&truncate("\"&'<>", 5), "&quot;&amp;&#039;&lt;&gt;");
        assert_render_escaped(&truncate("魑&魅", 2), "魑&amp;...");
        assert_render_escaped(&truncate(&CustomEscapedRender, 11), "escaped &co...");

        // non-ascii
        assert_render(&truncate("魑魅魍魎", 0), "...");
        assert_render(&truncate("魑魅魍魎", 1), "魑...");
        assert_render(&truncate("魑魅魍魎", 2), "魑魅...");
        assert_render(&truncate("魑魅魍魎", 3), "魑魅魍...");
        assert_render(&truncate("魑魅魍魎", 4), "魑魅魍魎");
        assert_render(&truncate("魑魅魍魎", 5), "魑魅魍魎");
    }

    #[cfg(feature = "json")]
    #[test]
    fn test_json() {
        assert_render(&json(""), "\"\"");
        assert_render(&json(&serde_json::json!({})), "{}");
        assert_render(
            &json("</script><script>alert(1)</script>"),
            "\"\\u003c/script\\u003e\\u003cscript\\u003ealert(1)\\u003c/script\\u003e\"",
        );
        assert_render(&json("a&b"), "\"a\\u0026b\"");
        assert_render(&json("a<b>c"), "\"a\\u003cb\\u003ec\"");
        assert_render(&json("it's"), "\"it\\u0027s\"");
        assert_render(&json("\u{2028}\u{2029}"), "\"\\u2028\\u2029\"");
        assert_render(&json("–"), "\"–\"");

        assert_render_escaped(&json(&123_i32), "123");
        assert_render_escaped(&json("Pokémon"), "&quot;Pokémon&quot;");
        assert_render_escaped(&json("</script>"), "&quot;&lt;/script&gt;&quot;");
    }

    #[cfg(feature = "json")]
    #[test]
    fn test_json_roundtrip_and_append() {
        for text in [
            "",
            "</ScRiPt><script>alert('test')</script>",
            "<!--<script>&'\"\\\n\t\0",
            "\\u003c\\u2028",
            "é\u{2027}\u{2028}\u{2029}\u{202a}🦀<&>",
        ] {
            let value = serde_json::json!({
                (text): [text, null, true, false, -123, 1.25, {"nested": text}]
            });
            let mut buf = Buffer::from("prefix:🦀");
            json(&value).render(&mut buf).unwrap();

            let rendered = buf.as_str().strip_prefix("prefix:🦀").unwrap();
            let decoded: serde_json::Value = serde_json::from_str(rendered).unwrap();
            assert_eq!(decoded, value);
            assert!(!rendered.contains(['<', '>', '&', '\'', '\u{2028}', '\u{2029}']));
        }
    }

    #[cfg(feature = "json")]
    #[test]
    fn test_json_collect_str() {
        struct Fragmented;

        impl fmt::Display for Fragmented {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                for fragment in
                    ["é", "<", "&", "\u{2028}", "\u{2029}", "'", "\\", "\"", "🦀"]
                {
                    f.write_str(fragment)?;
                }
                Ok(())
            }
        }

        impl serde::Serialize for Fragmented {
            fn serialize<S: serde::Serializer>(
                &self,
                serializer: S,
            ) -> Result<S::Ok, S::Error> {
                serializer.collect_str(self)
            }
        }

        let mut buf = Buffer::new();
        json(&Fragmented).render(&mut buf).unwrap();
        let decoded: String = serde_json::from_str(buf.as_str()).unwrap();
        assert_eq!(decoded, Fragmented.to_string());
        assert!(
            !buf.as_str()
                .contains(['<', '>', '&', '\'', '\u{2028}', '\u{2029}'])
        );
    }

    #[cfg(feature = "json")]
    #[test]
    fn test_json_serialization_error() {
        use serde::ser::{Error, SerializeSeq};

        struct FailingSerialize;

        impl serde::Serialize for FailingSerialize {
            fn serialize<S: serde::Serializer>(
                &self,
                serializer: S,
            ) -> Result<S::Ok, S::Error> {
                let mut sequence = serializer.serialize_seq(Some(2))?;
                sequence.serialize_element("</script>")?;
                Err(S::Error::custom("serialization failed"))
            }
        }

        let mut buf = Buffer::from("prefix:");
        let error = json(&FailingSerialize).render(&mut buf).unwrap_err();
        assert_eq!(error.to_string(), "serialization failed");
        assert!(buf.as_str().starts_with("prefix:"));
        assert!(!buf.as_str().contains("</script>"));
    }

    #[test]
    fn compine() {
        assert_render(
            &lower(&upper("Li Europan lingues es membres del sam familie.")),
            "li europan lingues es membres del sam familie.",
        );
        assert_render(&lower(&lower("ハートのＡ")), "ハートのａ");
        assert_render(&upper(&upper("ハートのＡ")), "ハートのＡ");

        assert_render(&truncate(&trim("\t起来！\r\n"), 1), "起...");
        assert_render(&truncate(&trim("\t起来！\r\n"), 3), "起来！");

        assert_render(&truncate(&lower("Was möchtest du?"), 10), "was möchte...");
        assert_render(&truncate(&upper("Was möchtest du?"), 10), "WAS MÖCHTE...");
        assert_render_escaped(&upper(&truncate("foo<br>bar", 7)), "FOO&lt;BR&gt;...");
    }
}
