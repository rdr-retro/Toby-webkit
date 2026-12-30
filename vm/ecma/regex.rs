//! Expresiones regulares: se traducen a instrucciones sencillas y se buscan
//! probando y volviendo atrás.
use super::value::Str;

pub struct Regex { pub source: Str, pub flags: Str, ins: Vec<Ins>, sets: Vec<Set>, pub caps: usize, regs: usize, pub names: Vec<(String, usize)>, icase: bool, multi: bool, dot: bool, unicode: bool, pub global: bool, pub sticky: bool, pub indices: bool, first: Option<u32>, starts: Option<Box<([bool; 256], bool, bool)>> }

#[derive(Default, Clone)]
struct Set { ranges: Vec<(u32, u32)>, not: bool, /** Las 256 primeras letras, ya miradas: un bit cada una. */ low: [u64; 4] }

enum Ins {
    Char(u32), Any, Set(usize),
    /// Prueba uno y deja apuntado el otro.
    Split(usize, usize), Jmp(usize), Save(usize), Clear(usize, usize),
    Start, End, Word(bool), Back(usize), BackName(Vec<usize>),
    /// Mira sin avanzar: hacia atrás, negada y dónde sigue.
    Look(bool, bool, usize), Done,
    Zero(usize), Mark(usize), Moved(usize),
    /// Contador, mínimo, máximo, si es ansioso y a dónde vuelve.
    Count(usize, u32, u32, bool, usize),
}

enum Node { Empty, Char(u32), Any, Set(Set), Cat(Vec<Node>), Alt(Vec<Node>), Group(Box<Node>, Option<usize>), Rep(Box<Node>, u32, u32, bool, usize, usize), Start, End, Word(bool), Back(usize), Named(String), Look(Box<Node>, bool, bool) }

struct Reader<'a> { s: &'a [u32], at: usize, caps: usize, names: Vec<(String, usize)>, unicode: bool, sets: bool, icase: bool, named: bool }
type Res<T> = Result<T, String>;

fn digit() -> Vec<(u32, u32)> { vec![(48, 57)] }
fn word() -> Vec<(u32, u32)> { vec![(48, 57), (65, 90), (95, 95), (97, 122)] }
fn space() -> Vec<(u32, u32)> { vec![(9, 13), (32, 32), (0xa0, 0xa0), (0x1680, 0x1680), (0x2000, 0x200a), (0x2028, 0x2029), (0x202f, 0x202f), (0x205f, 0x205f), (0x3000, 0x3000), (0xfeff, 0xfeff)] }
fn flip(mut r: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    r.sort();
    let (mut out, mut at) = (vec![], 0u32);
    for (a, b) in r { if a > at { out.push((at, a - 1)) } at = at.max(b + 1) }
    if at <= 0x10ffff { out.push((at, 0x10ffff)) }
    out
}
fn fold(c: u32) -> u32 {
    if c < 128 { return if (65..=90).contains(&c) { c + 32 } else { c } }
    char::from_u32(c).map_or(c, |c| { let mut l = c.to_lowercase(); match (l.next(), l.next()) { (Some(x), None) if (x as u32) >= 128 => x as u32, _ => c as u32 } })
}
/// Clases generales de caracteres. `unicode.txt` las trae seguidas, desde el 0:
/// cuántos hay (en base 36; nada es uno) y la letra de su clase, en este orden.
/// Sale de los datos públicos de Unicode 16.
const CLASSES: &str = "Lu Uppercase_Letter Ll Lowercase_Letter Lt Titlecase_Letter Lm Modifier_Letter Lo Other_Letter Mn Nonspacing_Mark Mc Spacing_Mark Me Enclosing_Mark Nd Decimal_Number Nl Letter_Number No Other_Number Pc Connector_Punctuation Pd Dash_Punctuation Ps Open_Punctuation Pe Close_Punctuation Pi Initial_Punctuation Pf Final_Punctuation Po Other_Punctuation Sm Math_Symbol Sc Currency_Symbol Sk Modifier_Symbol So Other_Symbol Zs Space_Separator Zl Line_Separator Zp Paragraph_Separator Cc Control Cf Format Cs Surrogate Co Private_Use Cn Unassigned";
fn class(name: &str) -> Option<Vec<(u32, u32)>> {
    let n = match name.split_once('=') { Some(("gc" | "General_Category", n)) => n, Some(_) => return None, None => name };
    let n = match n { "Letter" => "L", "Mark" | "Combining_Mark" => "M", "Number" => "N", "Punctuation" | "punct" => "P", "Symbol" => "S", "Separator" => "Z", "Other" => "C", "digit" => "Nd", "cntrl" => "Cc", n => n };
    let words: Vec<&str> = CLASSES.split(' ').collect();
    let hit: Vec<bool> = words.chunks(2).map(|w| w[0] == n || w[1] == n || n.len() == 1 && w[0].starts_with(n) || n == "LC" && matches!(w[0], "Lu" | "Ll" | "Lt")).collect();
    if !hit.contains(&true) { return None }
    let (mut out, mut at, mut len): (Vec<(u32, u32)>, u32, u32) = (vec![], 0, 0);
    for b in include_bytes!("unicode.txt") {
        let which = match b { b'0'..=b'9' => { len = len * 36 + (b - b'0') as u32; continue } b'a'..=b'z' => { len = len * 36 + (b - b'a') as u32 + 10; continue } b'A'..=b'Z' => b - b'A', b'!' => 26, b'#' => 27, b'$' => 28, _ => 29 };
        let n = len.max(1);
        if hit.get(which as usize) == Some(&true) { match out.last_mut() { Some(l) if l.1 + 1 == at => l.1 = at + n - 1, _ => out.push((at, at + n - 1)) } }
        (at, len) = (at + n, 0);
    }
    Some(out)
}
/// Propiedades de emojis y otras sueltas: de dónde a dónde, en hexadecimal.
/// Salen de los datos públicos de Unicode.
const SETS: &[(&str, &str, &str)] = &[
    ("Emoji", "Emoji", "23 2a 30-39 a9 ae 203c 2049 2122 2139 2194-2199 21a9-21aa 231a-231b 2328 23cf 23e9-23f3 23f8-23fa 24c2 25aa-25ab 25b6 25c0 25fb-25fe 2600-2604 260e 2611 2614-2615 2618 261d 2620 2622-2623 2626 262a 262e-262f 2638-263a 2640 2642 2648-2653 265f-2660 2663 2665-2666 2668 267b 267e-267f 2692-2697 2699 269b-269c 26a0-26a1 26a7 26aa-26ab 26b0-26b1 26bd-26be 26c4-26c5 26c8 26ce-26cf 26d1 26d3-26d4 26e9-26ea 26f0-26f5 26f7-26fa 26fd 2702 2705 2708-270d 270f 2712 2714 2716 271d 2721 2728 2733-2734 2744 2747 274c 274e 2753-2755 2757 2763-2764 2795-2797 27a1 27b0 27bf 2934-2935 2b05-2b07 2b1b-2b1c 2b50 2b55 3030 303d 3297 3299 1f004 1f0cf 1f170-1f171 1f17e-1f17f 1f18e 1f191-1f19a 1f1e6-1f1ff 1f201-1f202 1f21a 1f22f 1f232-1f23a 1f250-1f251 1f300-1f321 1f324-1f393 1f396-1f397 1f399-1f39b 1f39e-1f3f0 1f3f3-1f3f5 1f3f7-1f4fd 1f4ff-1f53d 1f549-1f54e 1f550-1f567 1f56f-1f570 1f573-1f57a 1f587 1f58a-1f58d 1f590 1f595-1f596 1f5a4-1f5a5 1f5a8 1f5b1-1f5b2 1f5bc 1f5c2-1f5c4 1f5d1-1f5d3 1f5dc-1f5de 1f5e1 1f5e3 1f5e8 1f5ef 1f5f3 1f5fa-1f64f 1f680-1f6c5 1f6cb-1f6d2 1f6d5-1f6d7 1f6dc-1f6e5 1f6e9 1f6eb-1f6ec 1f6f0 1f6f3-1f6fc 1f7e0-1f7eb 1f7f0 1f90c-1f93a 1f93c-1f945 1f947-1f9ff 1fa70-1fa7c 1fa80-1fa88 1fa90-1fabd 1fabf-1fac5 1face-1fadb 1fae0-1fae8 1faf0-1faf8"),
    ("Emoji_Presentation", "EPres", "231a-231b 23e9-23ec 23f0 23f3 25fd-25fe 2614-2615 2648-2653 267f 2693 26a1 26aa-26ab 26bd-26be 26c4-26c5 26ce 26d4 26ea 26f2-26f3 26f5 26fa 26fd 2705 270a-270b 2728 274c 274e 2753-2755 2757 2795-2797 27b0 27bf 2b1b-2b1c 2b50 2b55 1f004 1f0cf 1f18e 1f191-1f19a 1f1e6-1f1ff 1f201 1f21a 1f22f 1f232-1f236 1f238-1f23a 1f250-1f251 1f300-1f320 1f32d-1f335 1f337-1f37c 1f37e-1f393 1f3a0-1f3ca 1f3cf-1f3d3 1f3e0-1f3f0 1f3f4 1f3f8-1f43e 1f440 1f442-1f4fc 1f4ff-1f53d 1f54b-1f54e 1f550-1f567 1f57a 1f595-1f596 1f5a4 1f5fb-1f64f 1f680-1f6c5 1f6cc 1f6d0-1f6d2 1f6d5-1f6d7 1f6dc-1f6df 1f6eb-1f6ec 1f6f4-1f6fc 1f7e0-1f7eb 1f7f0 1f90c-1f93a 1f93c-1f945 1f947-1f9ff 1fa70-1fa7c 1fa80-1fa88 1fa90-1fabd 1fabf-1fac5 1face-1fadb 1fae0-1fae8 1faf0-1faf8"),
    ("Extended_Pictographic", "ExtPict", "a9 ae 203c 2049 2122 2139 2194-2199 21a9-21aa 231a-231b 2328 2388 23cf 23e9-23f3 23f8-23fa 24c2 25aa-25ab 25b6 25c0 25fb-25fe 2600-2605 2607-2612 2614-2685 2690-2705 2708-2712 2714 2716 271d 2721 2728 2733-2734 2744 2747 274c 274e 2753-2755 2757 2763-2767 2795-2797 27a1 27b0 27bf 2934-2935 2b05-2b07 2b1b-2b1c 2b50 2b55 3030 303d 3297 3299 1f000-1f0ff 1f10d-1f10f 1f12f 1f16c-1f171 1f17e-1f17f 1f18e 1f191-1f19a 1f1ad-1f1e5 1f201-1f20f 1f21a 1f22f 1f232-1f23a 1f23c-1f23f 1f249-1f3fa 1f400-1f53d 1f546-1f64f 1f680-1f6ff 1f774-1f77f 1f7d5-1f7ff 1f80c-1f80f 1f848-1f84f 1f85a-1f85f 1f888-1f88f 1f8ae-1f8ff 1f90c-1f93a 1f93c-1f945 1f947-1faff 1fc00-1fffd"),
    ("Emoji_Modifier_Base", "EBase", "261d 26f9 270a-270d 1f385 1f3c2-1f3c4 1f3c7 1f3ca-1f3cc 1f442-1f443 1f446-1f450 1f466-1f478 1f47c 1f481-1f483 1f485-1f487 1f48f 1f491 1f4aa 1f574-1f575 1f57a 1f590 1f595-1f596 1f645-1f647 1f64b-1f64f 1f6a3 1f6b4-1f6b6 1f6c0 1f6cc 1f90c 1f90f 1f918-1f91f 1f926 1f930-1f939 1f93c-1f93e 1f977 1f9b5-1f9b6 1f9b8-1f9b9 1f9bb 1f9cd-1f9cf 1f9d1-1f9dd 1fac3-1fac5 1faf0-1faf8"),
    ("Emoji_Component", "EComp", "23 2a 30-39 200d 20e3 fe0f 1f1e6-1f1ff 1f3fb-1f3ff 1f9b0-1f9b3 e0020-e007f"),
    ("Emoji_Modifier", "EMod", "1f3fb-1f3ff"),
    ("Regional_Indicator", "RI", "1f1e6-1f1ff"),
    ("Variation_Selector", "VS", "180b-180d 180f fe00-fe0f e0100-e01ef"),
    ("Join_Control", "Join_C", "200c-200d"),
    ("Dash", "Dash", "2d 58a 5be 1400 1806 2010-2015 2053 207b 208b 2212 2e17 2e1a 2e3a-2e3b 2e40 2e5d 301c 3030 30a0 fe31-fe32 fe58 fe63 ff0d 10ead"),
    ("Hex_Digit", "Hex", "30-39 41-46 61-66 ff10-ff19 ff21-ff26 ff41-ff46"),
    ("ASCII_Hex_Digit", "AHex", "30-39 41-46 61-66"),
    ("Default_Ignorable_Code_Point", "DI", "ad 34f 61c 115f-1160 17b4-17b5 180b-180f 200b-200f 202a-202e 2060-206f 3164 fe00-fe0f feff ffa0 fff0-fff8 1bca0-1bca3 1d173-1d17a e0000-e0fff"),
    ("Quotation_Mark", "QMark", "22 27 ab bb 2018-201f 2039-203a 2e42 300c-300f 301d-301f fe41-fe44 ff02 ff07 ff62-ff63"),
    ("Pattern_White_Space", "Pat_WS", "9-d 20 85 200e-200f 2028-2029"),
];
fn listed(name: &str) -> Option<Vec<(u32, u32)>> {
    // `RGI_Emoji` es de secuencias enteras: aquí, el dibujo con que empiezan.
    let name = if name == "RGI_Emoji" { "Emoji_Presentation" } else { name };
    let list = SETS.iter().find(|s| s.0 == name || s.1 == name)?.2;
    let hex = |s: &str| u32::from_str_radix(s, 16).unwrap_or(0);
    Some(list.split(' ').map(|r| r.split_once('-').map_or((hex(r), hex(r)), |(a, b)| (hex(a), hex(b)))).collect())
}
fn property(name: &str) -> Option<fn(char) -> bool> {
    let n = name.rsplit('=').next().unwrap_or(name);
    Some(match n {
        "L" | "Letter" | "Alphabetic" | "Alpha" => |c| c.is_alphabetic(),
        "Lu" | "Uppercase_Letter" | "Uppercase" => |c| c.is_uppercase(),
        "Ll" | "Lowercase_Letter" | "Lowercase" => |c| c.is_lowercase(),
        "N" | "Number" | "Nd" | "Decimal_Number" => |c| c.is_numeric(),
        "P" | "Punctuation" | "S" | "Symbol" | "Po" | "Sm" | "Sc" | "Sk" | "So" | "Pd" | "Ps" | "Pe" | "Pc" => |c| c.is_ascii_punctuation() || matches!(c as u32, 0xa1..=0xbf | 0xd7 | 0xf7 | 0x2010..=0x2bff | 0x3001..=0x303f | 0xfe30..=0xfe6f | 0xff01..=0xff0f | 0x1f000..=0x1faff),
        "Z" | "Separator" | "Zs" | "White_Space" | "space" => |c| c.is_whitespace(),
        "M" | "Mark" | "Mn" | "Mc" | "Diacritic" => |c| matches!(c as u32, 0x300..=0x36f | 0x483..=0x489 | 0x591..=0x5bd | 0x610..=0x61a | 0x64b..=0x65f | 0x900..=0x903 | 0x93a..=0x94f | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x20d0..=0x20ff | 0xfe00..=0xfe0f | 0xfe20..=0xfe2f),
        "C" | "Other" | "Cc" | "Control" => |c| c.is_control(),
        "Any" | "Assigned" => |_| true,
        "ASCII" => |c| c.is_ascii(),
        "ID_Start" | "IDS" | "XID_Start" => |c| c.is_alphabetic(),
        "ID_Continue" | "IDC" | "XID_Continue" => |c| c.is_alphanumeric() || c == '_',
        "Latin" | "Latn" => |c| c.is_ascii_alphabetic() || matches!(c as u32, 0xaa | 0xba | 0xc0..=0x24f | 0x1e00..=0x1eff | 0xff21..=0xff3a | 0xff41..=0xff5a) && !matches!(c as u32, 0xd7 | 0xf7),
        "Greek" | "Grek" => |c| matches!(c as u32, 0x370..=0x3ff | 0x1f00..=0x1fff), "Cyrillic" | "Cyrl" => |c| matches!(c as u32, 0x400..=0x52f | 0x1c80..=0x1c8f | 0x2de0..=0x2dff | 0xa640..=0xa69f),
        "Han" | "Hani" | "Ideographic" | "Unified_Ideograph" => |c| matches!(c as u32, 0x2e80..=0x2fd5 | 0x3005..=0x3007 | 0x3021..=0x3029 | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x323af),
        "Hiragana" | "Hira" => |c| matches!(c as u32, 0x3041..=0x309f), "Katakana" | "Kana" => |c| matches!(c as u32, 0x30a0..=0x30ff | 0x31f0..=0x31ff | 0xff66..=0xff9f), "Hangul" | "Hang" => |c| matches!(c as u32, 0x1100..=0x11ff | 0x3130..=0x318f | 0xac00..=0xd7af),
        "Arabic" | "Arab" => |c| matches!(c as u32, 0x600..=0x6ff | 0x750..=0x77f | 0x8a0..=0x8ff | 0xfb50..=0xfdff | 0xfe70..=0xfeff), "Hebrew" | "Hebr" => |c| matches!(c as u32, 0x591..=0x5f4 | 0xfb1d..=0xfb4f), "Syriac" | "Syrc" => |c| matches!(c as u32, 0x700..=0x74f | 0x860..=0x86a),
        "Thaana" | "Thaa" => |c| matches!(c as u32, 0x780..=0x7b1),
        "Mandaic" | "Mand" => |c| matches!(c as u32, 0x840..=0x85e),
        "Nko" | "Nkoo" => |c| matches!(c as u32, 0x7c0..=0x7ff),
        "Samaritan" | "Samr" => |c| matches!(c as u32, 0x800..=0x83e),
        "Adlam" | "Adlm" => |c| matches!(c as u32, 0x1e900..=0x1e95f),
        "Armenian" | "Armn" => |c| matches!(c as u32, 0x531..=0x58f | 0xfb13..=0xfb17),
        "Georgian" | "Geor" => |c| matches!(c as u32, 0x10a0..=0x10fa | 0x10fc..=0x10ff | 0x1c90..=0x1cbf | 0x2d00..=0x2d2d),
        "Bengali" | "Beng" => |c| matches!(c as u32, 0x980..=0x9fe),
        "Gurmukhi" | "Guru" => |c| matches!(c as u32, 0xa01..=0xa76),
        "Gujarati" | "Gujr" => |c| matches!(c as u32, 0xa81..=0xaff),
        "Tamil" | "Taml" => |c| matches!(c as u32, 0xb82..=0xbfa),
        "Telugu" | "Telu" => |c| matches!(c as u32, 0xc00..=0xc7f),
        "Kannada" | "Knda" => |c| matches!(c as u32, 0xc80..=0xcf3),
        "Malayalam" | "Mlym" => |c| matches!(c as u32, 0xd00..=0xd7f),
        "Sinhala" | "Sinh" => |c| matches!(c as u32, 0xd81..=0xdf4),
        "Lao" | "Laoo" => |c| matches!(c as u32, 0xe81..=0xedf),
        "Tibetan" | "Tibt" => |c| matches!(c as u32, 0xf00..=0xfda),
        "Myanmar" | "Mymr" => |c| matches!(c as u32, 0x1000..=0x109f),
        "Ethiopic" | "Ethi" => |c| matches!(c as u32, 0x1200..=0x139f | 0x2d80..=0x2dde),
        "Khmer" | "Khmr" => |c| matches!(c as u32, 0x1780..=0x17f9),
        "Mongolian" | "Mong" => |c| matches!(c as u32, 0x1820..=0x18aa),
        "Bopomofo" | "Bopo" => |c| matches!(c as u32, 0x3105..=0x312f | 0x31a0..=0x31bf),
        "Thai" => |c| matches!(c as u32, 0xe01..=0xe5b), "Devanagari" | "Deva" => |c| matches!(c as u32, 0x900..=0x97f),
        _ => return None,
    })
}
fn ranges_of(f: fn(char) -> bool) -> Vec<(u32, u32)> {
    let (mut out, mut from) = (vec![], None);
    for c in 0..=0x32000u32 {
        let y = char::from_u32(c).is_some_and(f);
        match (y, from) { (true, None) => from = Some(c), (false, Some(a)) => { out.push((a, c - 1)); from = None } _ => {} }
    }
    if let Some(a) = from { out.push((a, 0x10ffff)) }
    out
}

impl Reader<'_> {
    fn peek(&self) -> Option<char> { self.s.get(self.at).and_then(|c| char::from_u32(*c)) }
    fn eat(&mut self, c: char) -> bool { if self.peek() == Some(c) { self.at += 1; true } else { false } }
    fn looks(&self, t: &str) -> bool { t.chars().enumerate().all(|(i, c)| self.s.get(self.at + i) == Some(&(c as u32))) }
    fn alts(&mut self) -> Res<Node> {
        let mut all = vec![self.cat()?];
        while self.eat('|') { all.push(self.cat()?) }
        Ok(if all.len() == 1 { all.swap_remove(0) } else { Node::Alt(all) })
    }
    fn cat(&mut self) -> Res<Node> {
        let mut out = vec![];
        while self.at < self.s.len() && !matches!(self.peek(), Some('|' | ')')) {
            let before = self.caps;
            let n = self.atom()?;
            out.push(self.repeat(n, before)?);
        }
        Ok(match out.len() { 0 => Node::Empty, 1 => out.swap_remove(0), _ => Node::Cat(out) })
    }
    fn number(&mut self) -> Option<u32> {
        let from = self.at;
        let mut v = 0u32;
        while let Some(d) = self.peek().and_then(|c| c.to_digit(10)) { v = v.saturating_mul(10).saturating_add(d); self.at += 1 }
        (self.at > from).then_some(v)
    }
    fn repeat(&mut self, n: Node, before: usize) -> Res<Node> {
        let from = self.at;
        let (lo, hi) = match self.peek() {
            Some('*') => { self.at += 1; (0, u32::MAX) }
            Some('+') => { self.at += 1; (1, u32::MAX) }
            Some('?') => { self.at += 1; (0, 1) }
            Some('{') => {
                self.at += 1;
                let r = self.number().and_then(|lo| if self.eat('}') { Some((lo, lo)) } else if self.eat(',') { let hi = self.number().unwrap_or(u32::MAX); self.eat('}').then_some((lo, hi)) } else { None });
                match r { Some(r) => r, None => { if self.unicode { return Err("Incomplete quantifier".into()) } self.at = from; return Ok(n) } }
            }
            _ => return Ok(n),
        };
        if lo > hi { return Err("numbers out of order in {} quantifier".into()) }
        let greedy = !self.eat('?');
        Ok(Node::Rep(Box::new(n), lo, hi, greedy, before, self.caps))
    }
    fn atom(&mut self) -> Res<Node> {
        let c = self.s[self.at];
        self.at += 1;
        Ok(match char::from_u32(c) {
            Some('^') => Node::Start, Some('$') => Node::End, Some('.') => Node::Any,
            Some('(') => {
                let node = if self.eat('?') {
                    if self.eat(':') { Node::Group(Box::new(self.alts()?), None) }
                    else if self.eat('=') { Node::Look(Box::new(self.alts()?), false, false) }
                    else if self.eat('!') { Node::Look(Box::new(self.alts()?), false, true) }
                    else if self.looks("<=") { self.at += 2; Node::Look(Box::new(self.alts()?), true, false) }
                    else if self.looks("<!") { self.at += 2; Node::Look(Box::new(self.alts()?), true, true) }
                    else if self.eat('<') {
                        let n = self.name()?;
                        self.caps += 1;
                        let i = self.caps;
                        self.names.push((n, i));
                        Node::Group(Box::new(self.alts()?), Some(i))
                    } else { return Err("Invalid group".into()) }
                } else { self.caps += 1; let i = self.caps; Node::Group(Box::new(self.alts()?), Some(i)) };
                if !self.eat(')') { return Err("Unterminated group".into()) }
                node
            }
            Some(')') => return Err("Unmatched ')'".into()),
            Some('*' | '+' | '?') => return Err("Nothing to repeat".into()),
            Some('{') if self.unicode => return Err("Nothing to repeat".into()),
            Some('[') => Node::Set(self.class()?),
            Some('\\') => self.escape()?,
            _ => Node::Char(c),
        })
    }
    fn name(&mut self) -> Res<String> {
        let mut n = String::new();
        while let Some(c) = self.peek() { self.at += 1; if c == '>' { return if n.is_empty() { Err("Invalid capture group name".into()) } else { Ok(n) } } if c == '\\' { if let Some(c) = self.hex_escape('u').and_then(char::from_u32) { n.push(c) } self.at += 0; continue } n.push(c) }
        Err("Invalid capture group name".into())
    }
    fn hex(&mut self, n: usize) -> Option<u32> {
        let mut v = 0;
        for i in 0..n { v = v * 16 + self.s.get(self.at + i).and_then(|c| char::from_u32(*c)).and_then(|c| c.to_digit(16))? }
        self.at += n;
        Some(v)
    }
    /// Lo que sigue a `\x` o `\u`; no avanza si no encaja.
    fn hex_escape(&mut self, k: char) -> Option<u32> {
        if self.peek() == Some('u') && k == 'u' { self.at += 1 }
        if k == 'x' { return self.hex(2) }
        if self.peek() == Some('{') && self.unicode {
            let end = self.s[self.at..].iter().position(|c| *c == '}' as u32)? + self.at;
            let t: String = self.s[self.at + 1..end].iter().filter_map(|c| char::from_u32(*c)).collect();
            let v = u32::from_str_radix(&t, 16).ok()?;
            self.at = end + 1;
            return Some(v);
        }
        let hi = self.hex(4)?;
        if self.unicode && (0xd800..0xdc00).contains(&hi) && self.looks("\\u") {
            let at = self.at;
            self.at += 2;
            if let Some(lo) = self.hex(4) { if (0xdc00..0xe000).contains(&lo) { return Some(0x10000 + ((hi - 0xd800) << 10) + (lo - 0xdc00)) } }
            self.at = at;
        }
        Some(hi)
    }
    fn shorthand(&mut self, c: char) -> Res<Option<Vec<(u32, u32)>>> {
        Ok(Some(match c {
            'd' => digit(), 'D' => flip(digit()), 'w' => word(), 'W' => flip(word()), 's' => space(), 'S' => flip(space()),
            'p' | 'P' if self.unicode => {
                if !self.eat('{') { return Err("Invalid property name".into()) }
                let mut n = String::new();
                while let Some(x) = self.peek() { self.at += 1; if x == '}' { break } n.push(x) }
                let r = match listed(&n).or_else(|| class(&n)) { Some(r) => r, None => ranges_of(property(&n).ok_or("Invalid property name")?) };
                if c == 'P' { flip(r) } else { r }
            }
            _ => return Ok(None),
        }))
    }
    fn letter(&mut self, c: char, class: bool) -> Res<u32> {
        Ok(match c {
            'n' => 10, 'r' => 13, 't' => 9, 'v' => 11, 'f' => 12, 'b' if class => 8,
            '0' if !self.peek().is_some_and(|c| c.is_ascii_digit()) => 0,
            'c' => match self.peek() { Some(x) if x.is_ascii_alphabetic() || class && (x.is_ascii_digit() || x == '_') => { self.at += 1; x as u32 % 32 } _ => { self.at -= 1; '\\' as u32 } },
            'x' | 'u' => { let at = self.at; match self.hex_escape(c) { Some(v) => v, None if self.unicode => return Err("Invalid escape".into()), None => { self.at = at; c as u32 } } }
            '0'..='7' if !self.unicode => { let mut v = c as u32 - 48; while let Some(d) = self.peek().and_then(|c| c.to_digit(8)) { if v * 8 + d > 255 { break } v = v * 8 + d; self.at += 1 } v }
            c => { if self.unicode && c.is_ascii_alphanumeric() { return Err("Invalid escape".into()) } c as u32 }
        })
    }
    fn escape(&mut self) -> Res<Node> {
        let Some(&u) = self.s.get(self.at) else { return Err("\\ at end of pattern".into()) };
        self.at += 1;
        let Some(c) = char::from_u32(u) else { return Ok(Node::Char(u)) };
        if let Some(r) = self.shorthand(c)? { return Ok(Node::Set(Set { ranges: r, not: false, low: [0; 4] })) }
        Ok(match c {
            'b' => Node::Word(true), 'B' => Node::Word(false),
            '1'..='9' => {
                let at = self.at;
                self.at -= 1;
                let n = self.number().unwrap_or(0) as usize;
                // Hasta el final no se sabe cuántos grupos hay: se cuentan.
                let total = self.count_groups();
                if n <= total { Node::Back(n) } else if self.unicode { return Err("Invalid escape".into()) } else { self.at = at; Node::Char(self.letter(c, false)?) }
            }
            'k' if self.unicode || self.named => { if !self.eat('<') { return Err("Invalid named reference".into()) } Node::Named(self.name()?) }
            c => Node::Char(self.letter(c, false)?),
        })
    }
    fn count_groups(&self) -> usize {
        let (mut n, mut i, mut class) = (0, 0, false);
        let at = |i: usize| self.s.get(i).and_then(|c| char::from_u32(*c));
        while i < self.s.len() {
            match at(i) { Some('\\') => i += 1, Some('[') => class = true, Some(']') => class = false, Some('(') if !class => if at(i + 1) != Some('?') || at(i + 2) == Some('<') && !matches!(at(i + 3), Some('=' | '!')) { n += 1 }, _ => {} }
            i += 1;
        }
        n
    }
    fn class(&mut self) -> Res<Set> {
        let not = self.eat('^');
        let mut out: Vec<(u32, u32)> = vec![];
        loop {
            let Some(&c) = self.s.get(self.at) else { return Err("Unterminated character class".into()) };
            self.at += 1;
            if c == ']' as u32 { break }
            if self.sets {
                if c == '[' as u32 { let s = self.class()?; out.extend(if s.not { flip(s.ranges) } else { s.ranges }); continue }
                if c == '-' as u32 && self.eat('-') || c == '&' as u32 && self.eat('&') {
                    let keep = c == '&' as u32;
                    let next = if self.eat('[') { let s = self.class()?; if s.not { flip(s.ranges) } else { s.ranges } } else { match self.one()? { Ok(r) => r, Err(c) => vec![(c, c)] } };
                    // a menos b = lo que no está ni fuera de a ni en b.
                    let other = if keep { flip(next) } else { next };
                    let mut bad = flip(std::mem::take(&mut out));
                    bad.extend(other);
                    out = flip(bad);
                    continue;
                }
            }
            self.at -= 1;
            match self.one()? {
                Ok(r) => out.extend(r),
                Err(a) => {
                    if self.peek() == Some('-') && self.s.get(self.at + 1).is_some_and(|c| *c != ']' as u32) && !(self.sets && self.looks("--")) {
                        self.at += 1;
                        match self.one()? { Ok(r) => { out.push((a, a)); out.push((45, 45)); out.extend(r) } Err(b) => { if b < a { return Err("Range out of order in character class".into()) } out.push((a, b)) } }
                    } else { out.push((a, a)) }
                }
            }
        }
        if self.icase {
            for (a, b) in out.clone() { if b - a < 2000 { for c in a..=b { if let Some(ch) = char::from_u32(c) { for x in ch.to_lowercase().chain(ch.to_uppercase()) { if ch.to_lowercase().count() == 1 { out.push((x as u32, x as u32)) } } } } } }
        }
        out.sort();
        let mut merged: Vec<(u32, u32)> = vec![];
        for (a, b) in out { match merged.last_mut() { Some(l) if a <= l.1.saturating_add(1) => l.1 = l.1.max(b), _ => merged.push((a, b)) } }
        Ok(Set { ranges: merged, not, low: [0; 4] })
    }
    /// Pieza de una clase: un conjunto o una letra.
    fn one(&mut self) -> Res<Result<Vec<(u32, u32)>, u32>> {
        let Some(&c) = self.s.get(self.at) else { return Err("Unterminated character class".into()) };
        self.at += 1;
        if c != '\\' as u32 { return Ok(Err(c)) }
        let Some(&u) = self.s.get(self.at) else { return Err("\\ at end of pattern".into()) };
        self.at += 1;
        let Some(c) = char::from_u32(u) else { return Ok(Err(u)) };
        if let Some(r) = self.shorthand(c)? { return Ok(Ok(r)) }
        if c == '-' { return Ok(Err(45)) }
        Ok(Err(self.letter(c, true)?))
    }
}

struct Maker { ins: Vec<Ins>, sets: Vec<Set>, regs: usize, names: Vec<(String, usize)>, icase: bool, back: bool }
impl Maker {
    fn node(&mut self, n: &Node) -> Res<()> {
        match n {
            Node::Empty => {}
            Node::Char(c) => self.ins.push(Ins::Char(if self.icase { fold(*c) } else { *c })),
            Node::Any => self.ins.push(Ins::Any),
            Node::Set(s) => { self.sets.push(s.clone()); self.ins.push(Ins::Set(self.sets.len() - 1)) }
            // Mirando hacia atrás, las piezas van en orden contrario.
            Node::Cat(all) => if self.back { for n in all.iter().rev() { self.node(n)? } } else { for n in all { self.node(n)? } },
            Node::Alt(all) => {
                let mut ends = vec![];
                for (i, n) in all.iter().enumerate() {
                    if i + 1 == all.len() { self.node(n)?; break }
                    let at = self.ins.len();
                    self.ins.push(Ins::Jmp(0));
                    self.node(n)?;
                    ends.push(self.ins.len());
                    self.ins.push(Ins::Jmp(0));
                    self.ins[at] = Ins::Split(at + 1, self.ins.len());
                }
                let end = self.ins.len();
                for e in ends { self.ins[e] = Ins::Jmp(end) }
            }
            Node::Group(n, None) => self.node(n)?,
            Node::Group(n, Some(i)) => { let (a, b) = if self.back { (i * 2 + 1, i * 2) } else { (i * 2, i * 2 + 1) }; self.ins.push(Ins::Save(a)); self.node(n)?; self.ins.push(Ins::Save(b)) }
            Node::Rep(n, lo, hi, greedy, a, b) => {
                let clear = |m: &mut Self| if b > a { m.ins.push(Ins::Clear(a * 2 + 2, b * 2 + 2)) };
                let split = |m: &Self, yes: usize, no: usize| { let _ = m; if *greedy { Ins::Split(yes, no) } else { Ins::Split(no, yes) } };
                if *hi == 0 { return Ok(()) }
                if *lo == 0 && *hi == 1 {
                    let at = self.ins.len();
                    self.ins.push(Ins::Jmp(0));
                    clear(self);
                    self.node(n)?;
                    let end = self.ins.len();
                    self.ins[at] = split(self, at + 1, end);
                    return Ok(());
                }
                let simple = matches!(**n, Node::Char(_) | Node::Any | Node::Set(_));
                if *hi == u32::MAX && *lo <= 1 {
                    if *lo == 1 { clear(self); self.node(n)? }
                    let r = self.regs;
                    if !simple { self.regs += 1 }
                    let at = self.ins.len();
                    self.ins.push(Ins::Jmp(0));
                    if !simple { self.ins.push(Ins::Mark(r)) }
                    clear(self);
                    self.node(n)?;
                    // Una vuelta que no avanza no se repite.
                    if !simple { self.ins.push(Ins::Moved(r)) }
                    self.ins.push(Ins::Jmp(at));
                    let end = self.ins.len();
                    self.ins[at] = split(self, at + 1, end);
                    return Ok(());
                }
                let r = self.regs;
                self.regs += 2;
                self.ins.push(Ins::Zero(r));
                let enter = self.ins.len();
                self.ins.push(Ins::Jmp(0));
                let body = self.ins.len();
                self.ins.push(Ins::Mark(r + 1));
                clear(self);
                self.node(n)?;
                if *lo == 0 { self.ins.push(Ins::Moved(r + 1)) }
                let count = self.ins.len();
                self.ins.push(Ins::Count(r, *lo, *hi, *greedy, body));
                let end = self.ins.len();
                self.ins[enter] = if *lo == 0 { split(self, body, end) } else { Ins::Jmp(body) };
                let _ = count;
            }
            Node::Start => self.ins.push(Ins::Start), Node::End => self.ins.push(Ins::End), Node::Word(y) => self.ins.push(Ins::Word(*y)),
            Node::Back(i) => self.ins.push(Ins::Back(*i)),
            Node::Named(n) => { let all: Vec<usize> = self.names.iter().filter(|x| x.0 == *n).map(|x| x.1).collect(); if all.is_empty() { return Err("Invalid named capture referenced".into()) } self.ins.push(Ins::BackName(all)) }
            Node::Look(n, back, not) => {
                let at = self.ins.len();
                self.ins.push(Ins::Done);
                let old = std::mem::replace(&mut self.back, *back);
                self.node(n)?;
                self.back = old;
                self.ins.push(Ins::Done);
                self.ins[at] = Ins::Look(*back, *not, self.ins.len());
            }
        }
        Ok(())
    }
}

enum Undo { Try(usize, usize), Cap(usize, i32), Reg(usize, i32) }

pub trait Unit: Copy { fn u(self) -> u32; }
impl Unit for u8 { #[inline] fn u(self) -> u32 { self as u32 } }
impl Unit for u16 { #[inline] fn u(self) -> u32 { self as u32 } }

struct Run<'a, T> { re: &'a Regex, s: &'a [T], caps: Vec<i32>, regs: Vec<i32>, undo: Vec<Undo>, fuel: u64 }

impl Regex {
    pub fn new(source: &Str, flags: &Str) -> Result<Regex, String> {
        let f = flags.text();
        for (i, c) in f.chars().enumerate() { if !"dgimsuvy".contains(c) || f[..i].contains(c) || c == 'v' && f.contains('u') { return Err("Invalid flags".into()) } }
        let has = |c| f.contains(c);
        let unicode = has('u') || has('v');
        let units = source.to_units();
        let mut points = vec![];
        let mut i = 0;
        while i < units.len() {
            let a = units[i] as u32;
            if unicode && (0xd800..0xdc00).contains(&a) { if let Some(b) = units.get(i + 1).map(|b| *b as u32).filter(|b| (0xdc00..0xe000).contains(b)) { points.push(0x10000 + ((a - 0xd800) << 10) + (b - 0xdc00)); i += 2; continue } }
            points.push(a);
            i += 1;
        }
        let named = source.text().contains("(?<") && source.text().split("(?<").skip(1).any(|t| !t.starts_with(['=', '!']));
        let mut r = Reader { s: &points, at: 0, caps: 0, names: vec![], unicode, sets: has('v'), icase: has('i'), named };
        let tree = r.alts()?;
        if r.at < points.len() { return Err("Unmatched ')'".into()) }
        let (caps, names) = (r.caps, r.names);
        let mut m = Maker { ins: vec![], sets: vec![], regs: 0, names: names.clone(), icase: has('i'), back: false };
        m.node(&tree)?;
        m.ins.push(Ins::Done);
        // Si siempre empieza por la misma letra, se salta hasta ella.
        let first = match m.ins.first() { Some(Ins::Char(c)) if !has('i') && *c < 0x10000 => Some(*c), Some(Ins::Save(_)) => match m.ins.get(1) { Some(Ins::Char(c)) if !has('i') && *c < 0x10000 => Some(*c), _ => None }, _ => None };
        let mut out = Regex { starts: None, source: source.clone(), flags: flags.clone(), ins: m.ins, sets: m.sets, caps: caps + 1, regs: m.regs, names, icase: has('i'), multi: has('m'), dot: has('s'), unicode, global: has('g'), sticky: has('y'), indices: has('d'), first };
        out.sets.iter_mut().for_each(|x| { let has = |c: u32| x.ranges.iter().any(|r| (r.0..=r.1).contains(&c)); for c in 0..256u32 { if (has(c) || out.icase && has(fold(c))) != x.not { x.low[c as usize / 64] |= 1 << (c % 64) } } });
        out.starts = out.openings();
        Ok(out)
    }
    /// Por qué letras de las 256 primeras puede empezar, si las más altas
    /// también valen, y si además lo hace al principio del texto. Nada si puede
    /// no gastar ninguna.
    fn openings(&self) -> Option<Box<([bool; 256], bool, bool)>> {
        let mut out = Box::new(([false; 256], false, false));
        let (mut seen, mut work) = (vec![false; self.ins.len()], vec![0]);
        while let Some(pc) = work.pop() {
            if std::mem::replace(&mut seen[pc], true) { continue }
            match &self.ins[pc] {
                Ins::Char(c) => { for b in 0..256u32 { if b == *c || self.icase && fold(b) == *c { out.0[b as usize] = true } } out.1 |= *c > 255 || self.icase }
                Ins::Set(i) => { for b in 0..256usize { if self.sets[*i].low[b / 64] >> (b % 64) & 1 == 1 { out.0[b] = true } } out.1 = true }
                Ins::Split(a, b) => work.extend([*a, *b]),
                Ins::Jmp(a) | Ins::Look(_, _, a) => work.push(*a),
                Ins::Save(_) | Ins::Clear(..) | Ins::Word(_) | Ins::Zero(_) | Ins::Mark(_) => work.push(pc + 1),
                Ins::Start if !self.multi => out.2 = true,
                _ => return None,
            }
        }
        Some(out)
    }
    /// Busca desde `from`. Devuelve principio y final de cada grupo, -1 si no está.
    pub fn exec(&self, s: &Str, from: usize, sticky: bool) -> Result<Option<Vec<i32>>, &'static str> {
        if let Some(b) = s.as_latin() { self.find(b, from, sticky) } else if let Some(w) = s.as_wide() { self.find(w, from, sticky) } else { Ok(None) }
    }
    fn find<T: Unit>(&self, s: &[T], from: usize, sticky: bool) -> Result<Option<Vec<i32>>, &'static str> {
        let mut r = Run { re: self, s, caps: vec![-1; self.caps * 2], regs: vec![0; self.regs], undo: vec![], fuel: 200_000_000 };
        let mut at = from;
        while at <= s.len() {
            if let (Some(c), false) = (self.first, sticky) { match s[at..].iter().position(|x| x.u() == c) { Some(n) => at += n, None => return Ok(None) } }
            if let (Some(o), false) = (&self.starts, sticky) {
                if !(o.2 && at == 0) { match s[at..].iter().position(|x| { let c = x.u(); if c < 256 { o.0[c as usize] } else { o.1 } }) { Some(n) => at += n, None => return Ok(None) } }
            }
            r.caps.fill(-1);
            r.undo.clear();
            if let Some(end) = r.run(0, at, false)? { r.caps[0] = at as i32; r.caps[1] = end as i32; return Ok(Some(r.caps)) }
            if sticky { return Ok(None) }
            at += if self.unicode && at + 1 < s.len() && (0xd800..0xdc00).contains(&s[at].u()) { 2 } else { 1 };
        }
        Ok(None)
    }
}

impl<T: Unit> Run<'_, T> {
    /// Letra hacia delante o hacia atrás, y dónde queda la posición.
    #[inline]
    fn next(&self, at: usize, back: bool) -> Option<(u32, usize)> {
        if back {
            if at == 0 { return None }
            let c = self.s[at - 1].u();
            if self.re.unicode && at > 1 && (0xdc00..0xe000).contains(&c) { let h = self.s[at - 2].u(); if (0xd800..0xdc00).contains(&h) { return Some((0x10000 + ((h - 0xd800) << 10) + (c - 0xdc00), at - 2)) } }
            return Some((c, at - 1));
        }
        let c = self.s.get(at)?.u();
        if self.re.unicode && (0xd800..0xdc00).contains(&c) { if let Some(l) = self.s.get(at + 1).map(|l| l.u()).filter(|l| (0xdc00..0xe000).contains(l)) { return Some((0x10000 + ((c - 0xd800) << 10) + (l - 0xdc00), at + 2)) } }
        Some((c, at + 1))
    }
    fn in_set(&self, i: usize, c: u32) -> bool {
        let s = &self.re.sets[i];
        if c < 256 { return s.low[c as usize / 64] >> (c % 64) & 1 == 1 }
        let has = |c: u32| { let n = s.ranges.partition_point(|r| r.1 < c); s.ranges.get(n).is_some_and(|r| r.0 <= c) };
        (has(c) || self.re.icase && has(fold(c))) != s.not
    }
    fn is_word(&self, at: Option<usize>) -> bool { at.and_then(|i| self.s.get(i)).is_some_and(|c| { let c = c.u(); c < 128 && ((c as u8).is_ascii_alphanumeric() || c == 95) }) }
    fn set_cap(&mut self, i: usize, v: i32) { self.undo.push(Undo::Cap(i, self.caps[i])); self.caps[i] = v }
    fn set_reg(&mut self, i: usize, v: i32) { self.undo.push(Undo::Reg(i, self.regs[i])); self.regs[i] = v }

    fn run(&mut self, start: usize, at: usize, back: bool) -> Result<Option<usize>, &'static str> {
        let floor = self.undo.len();
        let (mut pc, mut at) = (start, at);
        let re = self.re;
        loop {
            self.fuel -= 1;
            if self.fuel == 0 { return Err("regex budget") }
            let good = match &re.ins[pc] {
                Ins::Char(c) => match self.next(at, back) { Some((x, n)) if x == *c || re.icase && fold(x) == *c => { at = n; true } _ => false },
                Ins::Any => match self.next(at, back) { Some((x, n)) if re.dot || !matches!(x, 10 | 13 | 0x2028 | 0x2029) => { at = n; true } _ => false },
                Ins::Set(i) => match self.next(at, back) { Some((x, n)) if self.in_set(*i, x) => { at = n; true } _ => false },
                Ins::Split(a, b) => { self.undo.push(Undo::Try(*b, at)); pc = *a; continue }
                Ins::Jmp(a) => { pc = *a; continue }
                Ins::Save(i) => { self.set_cap(*i, at as i32); true }
                Ins::Clear(a, b) => { for i in *a..*b { if self.caps[i] != -1 { self.set_cap(i, -1) } } true }
                Ins::Start => at == 0 || re.multi && matches!(self.s[at - 1].u(), 10 | 13 | 0x2028 | 0x2029),
                Ins::End => at == self.s.len() || re.multi && matches!(self.s[at].u(), 10 | 13 | 0x2028 | 0x2029),
                Ins::Word(y) => (self.is_word(at.checked_sub(1)) != self.is_word(Some(at))) == *y,
                Ins::Back(i) => self.back_ref(*i, &mut at, back),
                Ins::BackName(all) => { let i = all.iter().copied().find(|i| self.caps[i * 2] >= 0 && self.caps[i * 2 + 1] >= 0).unwrap_or(all[0]); self.back_ref(i, &mut at, back) }
                Ins::Look(b, not, next) => {
                    let mark = self.undo.len();
                    let got = self.run(pc + 1, at, *b)?.is_some();
                    if got && *not { self.back_to(mark) }
                    if got {
                        // Lo encontrado se queda, pero ya no se prueba otra forma.
                        let kept: Vec<Undo> = self.undo.drain(mark..).filter(|u| !matches!(u, Undo::Try(..))).collect();
                        self.undo.extend(kept);
                    }
                    if got != *not { pc = *next; continue }
                    false
                }
                Ins::Done => return Ok(Some(at)),
                Ins::Zero(r) => { self.set_reg(*r, 0); true }
                Ins::Mark(r) => { self.set_reg(*r, at as i32); true }
                Ins::Moved(r) => self.regs[*r] != at as i32,
                Ins::Count(r, lo, hi, greedy, body) => {
                    let n = self.regs[*r] as u32 + 1;
                    self.set_reg(*r, n as i32);
                    if n < *lo { pc = *body; continue }
                    if n < *hi && self.regs[*r + 1] != at as i32 {
                        if *greedy { self.undo.push(Undo::Try(pc + 1, at)); pc = *body; continue }
                        self.undo.push(Undo::Try(*body, at));
                    }
                    true
                }
            };
            if good { pc += 1; continue }
            loop {
                if self.undo.len() == floor { return Ok(None) }
                match self.undo.pop() { Some(Undo::Try(p, a)) => { pc = p; at = a; break } Some(Undo::Cap(i, v)) => self.caps[i] = v, Some(Undo::Reg(i, v)) => self.regs[i] = v, None => return Ok(None) }
            }
        }
    }
    fn back_to(&mut self, mark: usize) { while self.undo.len() > mark { match self.undo.pop() { Some(Undo::Cap(i, v)) => self.caps[i] = v, Some(Undo::Reg(i, v)) => self.regs[i] = v, _ => {} } } }
    fn back_ref(&mut self, i: usize, at: &mut usize, back: bool) -> bool {
        let (a, b) = (self.caps[i * 2], self.caps[i * 2 + 1]);
        if a < 0 || b < 0 { return true }
        let (a, n) = (a as usize, (b - a) as usize);
        let from = if back { match at.checked_sub(n) { Some(x) => x, None => return false } } else { *at };
        if from + n > self.s.len() { return false }
        for j in 0..n { let (x, y) = (self.s[a + j].u(), self.s[from + j].u()); if x != y && !(self.re.icase && fold(x) == fold(y)) { return false } }
        *at = if back { from } else { from + n };
        true
    }
}
