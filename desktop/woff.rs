//! Fuentes web: de WOFF2 a la fuente normal que saben leer las demás piezas.
//! Todo lo que llega es de fuera: cualquier cuenta que no cuadre da `None`.

const MOST: usize = 24 << 20;
const TAGS: [&[u8; 4]; 63] = [b"cmap", b"head", b"hhea", b"hmtx", b"maxp", b"name", b"OS/2", b"post", b"cvt ", b"fpgm", b"glyf", b"loca", b"prep", b"CFF ", b"VORG", b"EBDT", b"EBLC", b"gasp", b"hdmx", b"kern", b"LTSH", b"PCLT", b"VDMX", b"vhea", b"vmtx", b"BASE", b"GDEF", b"GPOS", b"GSUB", b"EBSC", b"JSTF", b"MATH", b"CBDT", b"CBLC", b"COLR", b"CPAL", b"SVG ", b"sbix", b"acnt", b"avar", b"bdat", b"bloc", b"bsln", b"cvar", b"fdsc", b"feat", b"fmtx", b"fvar", b"gvar", b"hsty", b"just", b"lcar", b"mort", b"morx", b"opbd", b"prop", b"trak", b"Zapf", b"Silf", b"Glat", b"Gloc", b"Feat", b"Sill"];

struct Bytes<'a> { b: &'a [u8], at: usize }
impl<'a> Bytes<'a> {
    fn new(b: &'a [u8]) -> Self { Self { b, at: 0 } }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> { let s = self.b.get(self.at..self.at.checked_add(n)?)?; self.at += n; Some(s) }
    fn u8(&mut self) -> Option<u8> { self.take(1).map(|s| s[0]) }
    fn u16(&mut self) -> Option<u16> { self.take(2).map(|s| u16::from_be_bytes([s[0], s[1]])) }
    fn u32(&mut self) -> Option<u32> { self.take(4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]])) }
    /// Número de largo variable, de siete en siete bits.
    fn long(&mut self) -> Option<usize> {
        let mut v = 0u32;
        for i in 0..5 {
            let b = self.u8()?;
            if i == 0 && b == 0x80 || v & 0xfe00_0000 != 0 { return None }
            v = v << 7 | (b & 0x7f) as u32;
            if b & 0x80 == 0 { return Some(v as usize) }
        }
        None
    }
    /// Número corto: casi siempre un byte.
    fn short(&mut self) -> Option<usize> { Some(match self.u8()? { 253 => self.u16()? as usize, 255 => self.u8()? as usize + 253, 254 => self.u8()? as usize + 506, n => n as usize }) }
}

/// Deja cualquier fuente admitida como TrueType u OpenType.
pub fn open(raw: &[u8]) -> Option<Vec<u8>> {
    match raw.get(..4)? {
        b"wOF2" => woff2(raw),
        [0, 1, 0, 0] | b"OTTO" | b"true" => Some(raw.to_vec()),
        _ => None,
    }
}

struct Table { tag: [u8; 4], size: usize, packed: Option<usize> }

fn woff2(raw: &[u8]) -> Option<Vec<u8>> {
    let mut r = Bytes::new(raw);
    r.take(4)?;
    let flavor = r.u32()?;
    if flavor == u32::from_be_bytes(*b"ttcf") { return None }
    r.u32()?;
    let count = r.u16()? as usize;
    r.take(6)?;
    let squeezed = r.u32()? as usize;
    r.take(24)?;
    let mut tables = Vec::new();
    for _ in 0..count {
        let flags = r.u8()?;
        let tag = match flags & 63 { 63 => r.take(4)?.try_into().ok()?, n => *TAGS[n as usize] };
        let size = r.long()?;
        let version = flags >> 6;
        let changed = if matches!(&tag, b"glyf" | b"loca") { version != 3 } else { version != 0 };
        let packed = if changed { Some(r.long()?) } else { None };
        tables.push(Table { tag, size, packed });
    }
    let total = tables.iter().try_fold(0usize, |n, t| n.checked_add(t.packed.unwrap_or(t.size)))?;
    if total > MOST { return None }
    let mut data = Vec::with_capacity(total);
    let from = std::io::Read::take(brotli_decompressor::Decompressor::new(r.take(squeezed)?, 4096), total as u64 + 1);
    { let mut from = from; std::io::Read::read_to_end(&mut from, &mut data).ok()?; }
    if data.len() != total { return None }
    let mut parts: Vec<([u8; 4], Vec<u8>)> = Vec::new();
    let mut d = Bytes::new(&data);
    let mut slices = Vec::new();
    for t in &tables { slices.push(d.take(t.packed.unwrap_or(t.size))?) }
    let find = |tag: &[u8; 4]| tables.iter().position(|t| &t.tag == tag);
    let mut lefts = Vec::new();
    for (t, s) in tables.iter().zip(&slices) {
        match (&t.tag, t.packed) {
            (b"glyf", Some(_)) => { let (glyf, loca, xs) = glyphs(s)?; lefts = xs; parts.push((*b"glyf", glyf)); parts.push((*b"loca", loca)) }
            (b"loca", Some(_)) => {}
            (b"hmtx", Some(_)) => {}
            (_, Some(_)) => return None,
            _ => parts.push((t.tag, s.to_vec())),
        }
    }
    if let Some(i) = find(b"hmtx").filter(|i| tables[*i].packed.is_some()) {
        let head = slices[find(b"hhea")?];
        parts.push((*b"hmtx", widths(slices[i], u16::from_be_bytes(head.get(34..36)?.try_into().ok()?) as usize, &lefts)?));
    }
    // Las direcciones de las letras van ahora siempre en largo.
    if find(b"glyf").is_some_and(|i| tables[i].packed.is_some()) { let h = parts.iter_mut().find(|p| &p.0 == b"head")?; h.1.get_mut(50..52)?.copy_from_slice(&[0, 1]) }
    Some(join(flavor, parts))
}

fn join(flavor: u32, mut parts: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    parts.sort_by_key(|p| p.0);
    let n = parts.len() as u16;
    let top = 15 - n.max(1).leading_zeros() as u16;
    let mut out = flavor.to_be_bytes().to_vec();
    for v in [n, 16 << top, top, n.wrapping_mul(16).wrapping_sub(16 << top)] { out.extend(v.to_be_bytes()) }
    let mut at = 12 + 16 * parts.len();
    for (tag, b) in &parts { out.extend(tag); out.extend([0; 4]); out.extend((at as u32).to_be_bytes()); out.extend((b.len() as u32).to_be_bytes()); at += b.len().next_multiple_of(4) }
    for (_, b) in &parts { out.extend(b); out.resize(out.len().next_multiple_of(4), 0) }
    out
}

fn widths(raw: &[u8], many: usize, lefts: &[i16]) -> Option<Vec<u8>> {
    let mut r = Bytes::new(raw);
    let flags = r.u8()?;
    let wide: Vec<u16> = (0..many).map(|_| r.u16()).collect::<Option<_>>()?;
    let mut side = |known: bool, from: usize, to: usize| -> Option<Vec<i16>> { (from..to).map(|i| if known { lefts.get(i).copied() } else { r.u16().map(|v| v as i16) }).collect() };
    let first = side(flags & 1 != 0, 0, many)?;
    let rest = side(flags & 2 != 0, many, lefts.len().max(many))?;
    let mut out = Vec::new();
    for (w, l) in wide.iter().zip(first) { out.extend(w.to_be_bytes()); out.extend(l.to_be_bytes()) }
    for l in rest { out.extend(l.to_be_bytes()) }
    Some(out)
}

/// Rehace las letras: aquí vienen repartidas en siete tiras de datos.
fn glyphs(raw: &[u8]) -> Option<(Vec<u8>, Vec<u8>, Vec<i16>)> {
    let mut r = Bytes::new(raw);
    r.u16()?;
    r.u16()?;
    let count = r.u16()? as usize;
    r.u16()?;
    let sizes: Vec<usize> = (0..7).map(|_| r.u32().map(|n| n as usize)).collect::<Option<_>>()?;
    let mut tape = |i: usize| r.take(sizes[i]).map(Bytes::new);
    let (mut lines, mut points, mut flags, mut coords, mut joined, boxes, mut code) = (tape(0)?, tape(1)?, tape(2)?, tape(3)?, tape(4)?, tape(5)?, tape(6)?);
    let (mut boxes, map) = { let mut b = boxes; let m = b.take(count.div_ceil(32) * 4)?; (b, m) };
    let (mut out, mut loca, mut lefts) = (Vec::new(), Vec::with_capacity(count * 4 + 4), Vec::with_capacity(count));
    for g in 0..count {
        loca.extend((out.len() as u32).to_be_bytes());
        if out.len() > MOST { return None }
        let own = map[g / 8] & (0x80 >> (g % 8)) != 0;
        let parts = lines.u16()? as i16;
        if parts == 0 { if own { return None } lefts.push(0); continue }
        if parts < 0 {
            // Hecha con otras letras: solo se copia.
            if !own { return None }
            let b = boxes.take(8)?;
            lefts.push(i16::from_be_bytes([b[0], b[1]]));
            out.extend((-1i16).to_be_bytes());
            out.extend(b);
            let mut has_code = false;
            loop {
                let f = joined.u16()?;
                let n = 2 + if f & 1 != 0 { 4 } else { 2 } + if f & 8 != 0 { 2 } else if f & 0x40 != 0 { 4 } else if f & 0x80 != 0 { 8 } else { 0 };
                out.extend(f.to_be_bytes());
                out.extend(joined.take(n)?);
                has_code |= f & 0x100 != 0;
                if f & 0x20 == 0 { break }
            }
            if has_code { let n = coords.short()?; out.extend((n as u16).to_be_bytes()); out.extend(code.take(n)?) }
        } else {
            let mut ends = Vec::with_capacity(parts as usize);
            let mut all = 0usize;
            for _ in 0..parts { all += points.short()?; ends.push(u16::try_from(all.checked_sub(1)?).ok()?) }
            let mut list = Vec::with_capacity(all);
            let (mut x, mut y) = (0i32, 0i32);
            for _ in 0..all {
                let f = flags.u8()?;
                let (dx, dy) = step(f & 0x7f, &mut coords)?;
                (x, y) = (x + dx, y + dy);
                list.push((f & 0x80 == 0, x, y));
            }
            let n = coords.short()?;
            let program = code.take(n)?;
            let area: [i16; 4] = if own { let b = boxes.take(8)?; [0, 2, 4, 6].map(|i| i16::from_be_bytes([b[i], b[i + 1]])) } else {
                let fit = |v: Option<i32>| i16::try_from(v.unwrap_or(0)).ok();
                [fit(list.iter().map(|p| p.1).min())?, fit(list.iter().map(|p| p.2).min())?, fit(list.iter().map(|p| p.1).max())?, fit(list.iter().map(|p| p.2).max())?]
            };
            lefts.push(area[0]);
            out.extend(parts.to_be_bytes());
            for v in area { out.extend(v.to_be_bytes()) }
            for e in ends { out.extend(e.to_be_bytes()) }
            out.extend((n as u16).to_be_bytes());
            out.extend(program);
            out.extend(list.iter().map(|p| p.0 as u8));
            let mut old = 0;
            for p in &list { out.extend(i16::try_from(p.1 - old).ok()?.to_be_bytes()); old = p.1 }
            old = 0;
            for p in &list { out.extend(i16::try_from(p.2 - old).ok()?.to_be_bytes()); old = p.2 }
        }
        out.resize(out.len().next_multiple_of(4), 0);
    }
    loca.extend((out.len() as u32).to_be_bytes());
    Some((out, loca, lefts))
}

/// Un punto respecto al anterior. Cuantos menos bytes, más cerca.
fn step(f: u8, r: &mut Bytes) -> Option<(i32, i32)> {
    let sign = |bit: i32, v: i32| if bit & 1 != 0 { v } else { -v };
    let k = f as i32;
    let mut b = || r.u8().map(|v| v as i32);
    Some(match f {
        0..=9 => (0, sign(k, ((k & 14) << 7) + b()?)),
        10..=19 => (sign(k, (((k - 10) & 14) << 7) + b()?), 0),
        20..=83 => { let (n, v) = (k - 20, b()?); (sign(k, 1 + (n & 0x30) + (v >> 4)), sign(k >> 1, 1 + ((n & 0x0c) << 2) + (v & 15))) }
        84..=119 => { let n = k - 84; let (v, w) = (b()?, b()?); (sign(k, 1 + ((n / 12) << 8) + v), sign(k >> 1, 1 + (((n % 12) >> 2) << 8) + w)) }
        120..=123 => { let (u, v, w) = (b()?, b()?, b()?); (sign(k, (u << 4) + (v >> 4)), sign(k >> 1, ((v & 15) << 8) + w)) }
        _ => { let (t, u, v, w) = (b()?, b()?, b()?, b()?); (sign(k, (t << 8) + u), sign(k >> 1, (v << 8) + w)) }
    })
}

/// Letras que se juntan en una: por la primera, las que siguen y el resultado.
pub type Ligatures = std::collections::HashMap<u16, Vec<(Vec<u16>, u16)>>;
pub fn ligatures(font: &[u8]) -> Ligatures {
    use ttf_parser::{gsub::SubstitutionSubtable, Face, Tag};
    let mut out = Ligatures::new();
    let Some(gsub) = Face::parse(font, 0).ok().and_then(|f| f.tables().gsub) else { return out };
    let mut seen = std::collections::BTreeSet::new();
    for f in gsub.features { if [b"liga", b"clig", b"rlig", b"ccmp"].iter().any(|t| f.tag == Tag::from_bytes(t)) { seen.extend(f.lookup_indices) } }
    for l in seen.into_iter().filter_map(|i| gsub.lookups.get(i)) {
        for i in 0..l.subtables.len() {
            let Some(SubstitutionSubtable::Ligature(t)) = l.subtables.get::<SubstitutionSubtable>(i) else { continue };
            for first in 0..=u16::MAX {
                let Some(set) = t.coverage.get(ttf_parser::GlyphId(first)).and_then(|n| t.ligature_sets.get(n)) else { continue };
                for lig in set { out.entry(first).or_default().push((lig.components.into_iter().map(|g| g.0).collect(), lig.glyph.0)) }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numbers_and_points_are_read_as_published() {
        assert_eq!(Bytes::new(&[0x3f]).long(), Some(63));
        assert_eq!(Bytes::new(&[0x81, 0x00]).long(), Some(128));
        assert_eq!(Bytes::new(&[0x80, 0x01]).long(), None);
        assert_eq!(Bytes::new(&[255, 253]).short(), Some(506));
        assert_eq!(Bytes::new(&[254, 0]).short(), Some(506));
        assert_eq!(Bytes::new(&[253, 1, 250]).short(), Some(506));
        assert_eq!(step(1, &mut Bytes::new(&[5])), Some((0, 5)));
        assert_eq!(step(10, &mut Bytes::new(&[5])), Some((-5, 0)));
        assert_eq!(step(23, &mut Bytes::new(&[0x21])), Some((3, 2)));
        assert_eq!(step(127, &mut Bytes::new(&[1, 0, 0, 7])), Some((256, 7)));
        assert!(step(127, &mut Bytes::new(&[1])).is_none());
    }
    #[test]
    fn broken_fonts_are_refused() {
        for n in 0..60 { assert!(open(&[b"wOF2".as_slice(), &vec![0xff; n]].concat()).is_none()) }
        assert!(open(b"<!doctype html>").is_none());
    }
}
