//! De texto a palabras. Se leen de una en una porque una barra puede ser una
//! división o el principio de una expresión regular según lo que haya antes.
use super::value::{blank, Key, Names, Str};

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    End,
    /// Nombre o palabra reservada; `true` si se ha escrito con escapes.
    Word(Key, bool),
    Private(Key),
    Punct(P),
    Num(f64),
    Big(String),
    Str(Str, bool),
    /// Trozo de plantilla: valor, texto tal cual y si es el último.
    Tmpl(Option<Str>, Str, bool),
    Regex(Str, Str),
}

macro_rules! puncts { ($($n:ident $t:literal)*) => {
    #[derive(Clone, Copy, Debug, PartialEq)] pub enum P { $($n),* }
    const PUNCTS: &[(P, &[u8])] = &[$((P::$n, $t)),*];
    impl P { pub fn text(self) -> &'static str { match self { $(P::$n => unsafe { std::str::from_utf8_unchecked($t) }),* } } }
} }
// De más largo a más corto: se toma el primero que encaja.
puncts! { UshrEq b">>>=" Dots b"..." SeqEq b"===" SneEq b"!==" ExpEq b"**=" ShlEq b"<<=" ShrEq b">>=" Ushr b">>>" AndAndEq b"&&=" OrOrEq b"||=" NullEq b"??="
    Arrow b"=>" EqEq b"==" Ne b"!=" Le b"<=" Ge b">=" AndAnd b"&&" OrOr b"||" Null b"??" OptDot b"?." Inc b"++" Dec b"--" AddEq b"+=" SubEq b"-=" MulEq b"*=" DivEq b"/=" ModEq b"%=" AndEq b"&=" OrEq b"|=" XorEq b"^=" Shl b"<<" Shr b">>" Exp b"**"
    LBrace b"{" RBrace b"}" LParen b"(" RParen b")" LBracket b"[" RBracket b"]" Dot b"." Semi b";" Comma b"," Lt b"<" Gt b">" Add b"+" Sub b"-" Mul b"*" Div b"/" Mod b"%" And b"&" Or b"|" Xor b"^" Not b"!" BitNot b"~" Quest b"?" Colon b":" Eq b"=" }

pub struct Lexer<'a> { pub src: &'a [u8], pub text: &'a str, pub at: usize }

pub type Bad = (u32, String);

fn id_start(c: char) -> bool { c.is_ascii_alphabetic() || c == '$' || c == '_' || c as u32 > 127 && (c.is_alphabetic() || matches!(c, '\u{2118}' | '\u{212e}' | '\u{309b}' | '\u{309c}')) }
fn id_part(c: char) -> bool { id_start(c) || c.is_ascii_digit() || c as u32 > 127 && (c.is_numeric() || matches!(c as u32, 0x200c | 0x200d | 0xb7 | 0x300..=0x36f | 0x203f | 0x2040 | 0x20d0..=0x20f0 | 0xfe00..=0xfe0f | 0x483..=0x487 | 0x591..=0x5c7 | 0x610..=0x61a | 0x64b..=0x65f | 0x900..=0x903 | 0x93a..=0x94f)) }

impl<'a> Lexer<'a> {
    pub fn new(text: &'a str) -> Self {
        let mut l = Lexer { src: text.as_bytes(), text, at: 0 };
        if text.starts_with("#!") { l.line() }
        l
    }
    fn line(&mut self) { while let Some(c) = self.char() { if matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}') { break } self.at += c.len_utf8() } }
    fn char(&self) -> Option<char> {
        let b = *self.src.get(self.at)?;
        if b < 128 { Some(b as char) } else { self.text[self.at..].chars().next() }
    }
    fn bad<T>(&self, m: &str) -> Result<T, Bad> { Err((self.at as u32, m.to_owned())) }

    /// Salta blancos y comentarios. Cierto si había un salto de línea.
    pub fn space(&mut self) -> Result<bool, Bad> {
        let mut nl = false;
        loop {
            match self.src.get(self.at) {
                Some(b' ' | b'\t' | 11 | 12) => self.at += 1,
                Some(b'\n' | b'\r') => { nl = true; self.at += 1 }
                Some(b'/') if self.src.get(self.at + 1) == Some(&b'/') => self.line(),
                Some(b'/') if self.src.get(self.at + 1) == Some(&b'*') => {
                    let Some(n) = self.text[self.at + 2..].find("*/") else { return self.bad("Invalid or unexpected token") };
                    nl |= self.text[self.at..self.at + 2 + n].contains(['\n', '\r', '\u{2028}', '\u{2029}']);
                    self.at += n + 4;
                }
                // Comentarios de HTML, que aún se ven en páginas viejas.
                Some(b'<') if self.src[self.at..].starts_with(b"<!--") => self.line(),
                Some(b'-') if (nl || self.at == 0) && self.src[self.at..].starts_with(b"-->") => self.line(),
                Some(b) if *b > 127 => match self.char() {
                    Some(c) if (c as u32) < 65536 && blank(c as u16) => { nl |= matches!(c, '\u{2028}' | '\u{2029}'); self.at += c.len_utf8() }
                    _ => return Ok(nl),
                },
                _ => return Ok(nl),
            }
        }
    }

    pub fn token(&mut self, names: &mut Names, regex: bool) -> Result<Tok, Bad> {
        let Some(c) = self.char() else { return Ok(Tok::End) };
        match c {
            '0'..='9' => self.number(),
            '.' if self.src.get(self.at + 1).is_some_and(u8::is_ascii_digit) => self.number(),
            '"' | '\'' => self.string(c as u8),
            '`' => { self.at += 1; self.template() }
            '#' => {
                self.at += 1;
                let (w, _) = self.word()?;
                Ok(Tok::Private(names.name(&Str::new(&format!("#{w}")))))
            }
            '/' if regex => self.regex(),
            c if id_start(c) || c == '\\' => {
                let from = self.at;
                while self.src.get(self.at).is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'$') { self.at += 1 }
                if self.src.get(self.at).is_none_or(|b| *b < 128 && *b != b'\\') { return Ok(Tok::Word(names.name(&Str::new(&self.text[from..self.at])), false)) }
                self.at = from;
                let (w, esc) = self.word()?;
                Ok(Tok::Word(names.name(&Str::new(&w)), esc))
            }
            _ => {
                let rest = &self.src[self.at..];
                for (p, t) in PUNCTS {
                    if rest.starts_with(t) {
                        // `a?.5:b` es una condición, no un `?.`.
                        if *p == P::OptDot && rest.get(2).is_some_and(u8::is_ascii_digit) { continue }
                        self.at += t.len();
                        return Ok(Tok::Punct(*p));
                    }
                }
                self.bad("Invalid or unexpected token")
            }
        }
    }
    fn word(&mut self) -> Result<(String, bool), Bad> {
        let (mut out, mut esc) = (String::new(), false);
        while let Some(c) = self.char() {
            if c == '\\' {
                esc = true;
                self.at += 1;
                if self.src.get(self.at) != Some(&b'u') { return self.bad("Invalid Unicode escape sequence") }
                self.at += 1;
                let Some(c) = self.unicode().and_then(char::from_u32).filter(|c| if out.is_empty() { id_start(*c) } else { id_part(*c) }) else { return self.bad("Invalid Unicode escape sequence") };
                out.push(c);
            } else if if out.is_empty() { id_start(c) } else { id_part(c) } { out.push(c); self.at += c.len_utf8() } else { break }
        }
        if out.is_empty() { return self.bad("Invalid or unexpected token") }
        Ok((out, esc))
    }
    /// Tras `\u`: cuatro cifras o `{…}`.
    fn unicode(&mut self) -> Option<u32> {
        if self.src.get(self.at) == Some(&b'{') {
            let end = self.text[self.at..].find('}')? + self.at;
            let v = u32::from_str_radix(&self.text[self.at + 1..end], 16).ok().filter(|v| *v <= 0x10ffff)?;
            self.at = end + 1;
            return Some(v);
        }
        self.hex(4)
    }
    fn hex(&mut self, n: usize) -> Option<u32> {
        let h = self.text.get(self.at..self.at + n)?;
        if !h.bytes().all(|b| b.is_ascii_hexdigit()) { return None }
        self.at += n;
        u32::from_str_radix(h, 16).ok()
    }
    fn digits(&mut self, r: u32) -> String {
        let mut out = String::new();
        while let Some(b) = self.src.get(self.at) {
            if (*b as char).is_digit(r) { out.push(*b as char) } else if *b != b'_' { break }
            self.at += 1;
        }
        out
    }
    fn number(&mut self) -> Result<Tok, Bad> {
        if self.src[self.at] == b'0' {
            if let Some((r, p)) = match self.src.get(self.at + 1) { Some(b'x' | b'X') => Some((16, "0x")), Some(b'o' | b'O') => Some((8, "0o")), Some(b'b' | b'B') => Some((2, "0b")), _ => None } {
                self.at += 2;
                let d = self.digits(r);
                if d.is_empty() { return self.bad("Invalid or unexpected token") }
                if self.src.get(self.at) == Some(&b'n') { self.at += 1; return Ok(Tok::Big(format!("{p}{d}"))) }
                return self.after(Tok::Num(super::value::radix_num(&d, r).unwrap_or(f64::NAN)));
            }
            // 017 es octal en las páginas viejas.
            if self.src.get(self.at + 1).is_some_and(u8::is_ascii_digit) {
                let d = self.digits(10);
                if d.bytes().all(|b| b < b'8') { return self.after(Tok::Num(super::value::radix_num(&d, 8).unwrap_or(f64::NAN))) }
                return self.after(Tok::Num(d.parse().unwrap_or(f64::NAN)));
            }
        }
        let mut t = self.digits(10);
        if self.src.get(self.at) == Some(&b'n') { self.at += 1; return Ok(Tok::Big(t)) }
        if self.src.get(self.at) == Some(&b'.') { self.at += 1; t.push('.'); t += &self.digits(10) }
        if matches!(self.src.get(self.at), Some(b'e' | b'E')) {
            self.at += 1;
            t.push('e');
            if let Some(s @ (b'+' | b'-')) = self.src.get(self.at) { t.push(*s as char); self.at += 1 }
            let d = self.digits(10);
            if d.is_empty() { return self.bad("Invalid or unexpected token") }
            t += &d;
        }
        let v = if t.starts_with('.') { format!("0{t}").parse() } else { t.parse() };
        self.after(Tok::Num(v.unwrap_or(f64::NAN)))
    }
    fn after(&self, t: Tok) -> Result<Tok, Bad> { if self.char().is_some_and(id_start) { self.bad("Invalid or unexpected token") } else { Ok(t) } }

    /// Escape de texto; deja las letras en `out`. Falso si no es válido.
    fn escape(&mut self, out: &mut Vec<u16>, template: bool) -> bool {
        let Some(c) = self.char() else { return false };
        self.at += c.len_utf8();
        let mut one = |v: u32| if v > 0xffff { out.extend([0xd800 + ((v - 0x10000) >> 10) as u16, 0xdc00 + ((v - 0x10000) & 0x3ff) as u16]) } else { out.push(v as u16) };
        match c {
            'n' => one(10), 't' => one(9), 'r' => one(13), 'b' => one(8), 'v' => one(11), 'f' => one(12),
            '\r' => if self.src.get(self.at) == Some(&b'\n') { self.at += 1 },
            '\n' | '\u{2028}' | '\u{2029}' => {}
            'x' => match self.hex(2) { Some(v) => one(v), None => return false },
            'u' => match self.unicode() { Some(v) => one(v), None => return false },
            '0' if !self.src.get(self.at).is_some_and(u8::is_ascii_digit) => one(0),
            '0'..='9' if template => return false,
            '0'..='7' => {
                let mut v = c as u32 - 48;
                for _ in 0..2 { match self.src.get(self.at) { Some(d @ b'0'..=b'7') if v * 8 + ((d - 48) as u32) < 256 => { v = v * 8 + (d - 48) as u32; self.at += 1 } _ => break } }
                one(v)
            }
            c => one(c as u32),
        }
        true
    }
    fn string(&mut self, q: u8) -> Result<Tok, Bad> {
        self.at += 1;
        let from = self.at;
        // Lo normal: letras sencillas y sin escapes.
        while self.src.get(self.at).is_some_and(|b| *b != q && *b != b'\\' && *b != b'\n' && *b != b'\r' && *b < 128) { self.at += 1 }
        if self.src.get(self.at) == Some(&q) { self.at += 1; return Ok(Tok::Str(Str::latin(&self.src[from..self.at - 1]), false)) }
        let mut out: Vec<u16> = self.src[from..self.at].iter().map(|b| *b as u16).collect();
        let mut esc = false;
        loop {
            let Some(c) = self.char() else { return self.bad("Invalid or unexpected token") };
            if c == '\n' || c == '\r' { return self.bad("Invalid or unexpected token") }
            self.at += c.len_utf8();
            if c as u32 == q as u32 { return Ok(Tok::Str(Str::units(&out), esc)) }
            if c == '\\' { esc = true; if !self.escape(&mut out, false) { return self.bad("Invalid escape sequence") } } else { let mut b = [0; 2]; out.extend_from_slice(c.encode_utf16(&mut b)) }
        }
    }
    /// Trozo de plantilla, ya pasada la comilla o la llave que lo abre.
    pub fn template(&mut self) -> Result<Tok, Bad> {
        let (mut out, mut raw, mut good) = (vec![], String::new(), true);
        loop {
            let Some(c) = self.char() else { return self.bad("Unterminated template literal") };
            let from = self.at;
            self.at += c.len_utf8();
            match c {
                '`' => return Ok(Tok::Tmpl(good.then(|| Str::units(&out)), Str::new(&raw), true)),
                '$' if self.src.get(self.at) == Some(&b'{') => { self.at += 1; return Ok(Tok::Tmpl(good.then(|| Str::units(&out)), Str::new(&raw), false)) }
                '\\' => { good &= self.escape(&mut out, true); raw += &self.text[from..self.at].replace("\r\n", "\n").replace('\r', "\n") }
                '\r' => { if self.src.get(self.at) == Some(&b'\n') { self.at += 1 } out.push(10); raw.push('\n') }
                c => { let mut b = [0; 2]; out.extend_from_slice(c.encode_utf16(&mut b)); raw.push(c) }
            }
        }
    }
    fn regex(&mut self) -> Result<Tok, Bad> {
        self.at += 1;
        let (from, mut class) = (self.at, false);
        loop {
            match self.char() {
                None | Some('\n' | '\r' | '\u{2028}' | '\u{2029}') => return self.bad("Invalid regular expression: missing /"),
                Some('\\') => { self.at += 1; if let Some(c) = self.char() { self.at += c.len_utf8() } }
                Some('[') => { class = true; self.at += 1 }
                Some(']') => { class = false; self.at += 1 }
                Some('/') if !class => break,
                Some(c) => self.at += c.len_utf8(),
            }
        }
        let body = &self.text[from..self.at];
        self.at += 1;
        let from = self.at;
        while self.char().is_some_and(id_part) { self.at += 1 }
        Ok(Tok::Regex(Str::new(body), Str::new(&self.text[from..self.at])))
    }
}
