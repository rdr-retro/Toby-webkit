//! Cifrado que las páginas piden con `crypto.subtle`: AES, HMAC y claves
//! derivadas. Lo de números grandes (RSA y curvas) está en `dom.js`.
use super::page::digest;

fn times(mut a: u8, mut b: u8) -> u8 { let mut r = 0; while b > 0 { if b & 1 != 0 { r ^= a } a = a << 1 ^ if a & 0x80 != 0 { 0x1b } else { 0 }; b >>= 1 } r }
struct Boxes { go: [u8; 256], back: [u8; 256] }
fn boxes() -> &'static Boxes {
    static B: std::sync::OnceLock<Boxes> = std::sync::OnceLock::new();
    B.get_or_init(|| {
        let mut b = Boxes { go: [0; 256], back: [0; 256] };
        let (mut p, mut q) = (1u8, 1u8);
        // `q` es siempre el inverso de `p`: se recorren todos multiplicando por 3.
        loop {
            p = times(p, 3);
            q = times(q, 0xf6);
            let s = q ^ q.rotate_left(1) ^ q.rotate_left(2) ^ q.rotate_left(3) ^ q.rotate_left(4) ^ 0x63;
            b.go[p as usize] = s;
            if p == 1 { break }
        }
        b.go[0] = 0x63;
        for i in 0..256 { b.back[b.go[i] as usize] = i as u8 }
        b
    })
}
pub struct Aes { keys: Vec<[u8; 16]> }
impl Aes {
    pub fn new(key: &[u8]) -> Option<Aes> {
        let n = match key.len() { 16 => 4, 24 => 6, 32 => 8, _ => return None };
        let b = boxes();
        let mut w: Vec<[u8; 4]> = key.chunks(4).map(|c| [c[0], c[1], c[2], c[3]]).collect();
        let mut round = 1u8;
        for i in n..4 * (n + 7) {
            let mut t = w[i - 1];
            if i % n == 0 { t = [t[1], t[2], t[3], t[0]].map(|x| b.go[x as usize]); t[0] ^= round; round = times(round, 2) } else if n == 8 && i % n == 4 { t = t.map(|x| b.go[x as usize]) }
            let old = w[i - n];
            w.push([0, 1, 2, 3].map(|j| old[j] ^ t[j]));
        }
        Some(Aes { keys: w.chunks(4).map(|c| { let mut k = [0; 16]; for (i, x) in c.iter().flatten().enumerate() { k[i] = *x } k }).collect() })
    }
    fn mix(s: &mut [u8; 16], k: &[u8; 16]) { for (a, b) in s.iter_mut().zip(k) { *a ^= b } }
    pub fn lock(&self, mut s: [u8; 16]) -> [u8; 16] {
        let b = boxes();
        Self::mix(&mut s, &self.keys[0]);
        let last = self.keys.len() - 1;
        for r in 1..=last {
            let mut t = [0; 16];
            for c in 0..4 { for i in 0..4 { t[c * 4 + i] = b.go[s[(c + i) % 4 * 4 + i] as usize] } }
            if r < last { for c in t.chunks_mut(4) { let (a, x) = ([c[0], c[1], c[2], c[3]], c[0] ^ c[1] ^ c[2] ^ c[3]); for i in 0..4 { c[i] = a[i] ^ x ^ times(a[i] ^ a[(i + 1) % 4], 2) } } }
            s = t;
            Self::mix(&mut s, &self.keys[r]);
        }
        s
    }
    pub fn open(&self, mut s: [u8; 16]) -> [u8; 16] {
        let b = boxes();
        let last = self.keys.len() - 1;
        Self::mix(&mut s, &self.keys[last]);
        for r in (0..last).rev() {
            let mut t = [0; 16];
            for c in 0..4 { for i in 0..4 { t[(c + i) % 4 * 4 + i] = b.back[s[c * 4 + i] as usize] } }
            s = t;
            Self::mix(&mut s, &self.keys[r]);
            if r > 0 { for c in s.chunks_mut(4) { let a = [c[0], c[1], c[2], c[3]]; for i in 0..4 { c[i] = times(a[i], 14) ^ times(a[(i + 1) % 4], 11) ^ times(a[(i + 2) % 4], 13) ^ times(a[(i + 3) % 4], 9) } } }
        }
        s
    }
    /// Suma al texto lo que sale de cifrar un contador; `bits` son los que cuentan.
    fn count(&self, start: [u8; 16], bits: u32, data: &mut [u8]) {
        let mask = if bits >= 128 { u128::MAX } else { (1 << bits) - 1 };
        let first = u128::from_be_bytes(start);
        for (i, part) in data.chunks_mut(16).enumerate() { let n = first & !mask | first.wrapping_add(i as u128) & mask; for (d, k) in part.iter_mut().zip(self.lock(n.to_be_bytes())) { *d ^= k } }
    }
}
fn block(b: &[u8]) -> [u8; 16] { let mut x = [0; 16]; x[..b.len().min(16)].copy_from_slice(&b[..b.len().min(16)]); x }

fn hash(h: u128, parts: [&[u8]; 2]) -> impl FnOnce(u128) -> u128 + use<> {
    let step = move |y: u128| { let (mut z, mut v) = (0u128, h); for i in (0..128).rev() { if y >> i & 1 == 1 { z ^= v } v = v >> 1 ^ if v & 1 == 1 { 0xe1 << 120 } else { 0 } } z };
    let mut y = 0;
    for p in parts { for b in p.chunks(16) { y = step(y ^ u128::from_be_bytes(block(b))) } }
    move |last| step(y ^ last)
}
/// AES-GCM. Al abrir, nada si el sello no cuadra.
pub fn gcm(key: &[u8], iv: &[u8], extra: &[u8], data: &[u8], tag: usize, lock: bool) -> Option<Vec<u8>> {
    let a = Aes::new(key)?;
    if iv.is_empty() || !(4..=16).contains(&tag) { return None }
    let h = u128::from_be_bytes(a.lock([0; 16]));
    let first = if iv.len() == 12 { let mut b = block(iv); b[15] = 1; b } else { hash(h, [iv, &[]])((iv.len() as u128) * 8).to_be_bytes() };
    let seal = |c: &[u8]| { let s = hash(h, [extra, c])((extra.len() as u128 * 8) << 64 | c.len() as u128 * 8); (s ^ u128::from_be_bytes(a.lock(first))).to_be_bytes() };
    let mut next = first;
    let n = u32::from_be_bytes(next[12..].try_into().ok()?).wrapping_add(1);
    next[12..].copy_from_slice(&n.to_be_bytes());
    if lock {
        let mut out = data.to_vec();
        a.count(next, 32, &mut out);
        let t = seal(&out);
        out.extend_from_slice(&t[..tag]);
        return Some(out);
    }
    let (body, mark) = data.split_at_checked(data.len().checked_sub(tag)?)?;
    if seal(body).iter().zip(mark).fold(0, |n, (a, b)| n | (a ^ b)) != 0 { return None }
    let mut out = body.to_vec();
    a.count(next, 32, &mut out);
    Some(out)
}
pub fn cbc(key: &[u8], iv: &[u8], data: &[u8], lock: bool) -> Option<Vec<u8>> {
    let a = Aes::new(key)?;
    let mut last: [u8; 16] = iv.try_into().ok()?;
    let mut out = Vec::with_capacity(data.len() + 16);
    if lock {
        let pad = 16 - data.len() % 16;
        for b in [data, &vec![pad as u8; pad]].concat().chunks(16) { let mut x = block(b); Aes::mix(&mut x, &last); last = a.lock(x); out.extend_from_slice(&last) }
        return Some(out);
    }
    if data.is_empty() || data.len() % 16 != 0 { return None }
    for b in data.chunks(16) { let c = block(b); let mut x = a.open(c); Aes::mix(&mut x, &last); last = c; out.extend_from_slice(&x) }
    let pad = *out.last()? as usize;
    if !(1..=16).contains(&pad) || out[out.len() - pad..].iter().any(|b| *b as usize != pad) { return None }
    out.truncate(out.len() - pad);
    Some(out)
}
pub fn ctr(key: &[u8], start: &[u8], bits: u32, data: &[u8]) -> Option<Vec<u8>> {
    if !(1..=128).contains(&bits) { return None }
    let mut out = data.to_vec();
    Aes::new(key)?.count(start.try_into().ok()?, bits, &mut out);
    Some(out)
}
fn width(name: &str) -> usize { if matches!(name, "SHA-384" | "SHA-512") { 128 } else { 64 } }
pub fn hmac(name: &str, key: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    let n = width(name);
    let mut k = if key.len() > n { digest(name, key)? } else { key.to_vec() };
    k.resize(n, 0);
    let side = |x: u8, d: &[u8]| digest(name, &k.iter().map(|b| b ^ x).chain(d.iter().copied()).collect::<Vec<_>>());
    side(0x5c, &side(0x36, data)?)
}
pub fn pbkdf2(name: &str, word: &[u8], salt: &[u8], times: u32, len: usize) -> Option<Vec<u8>> {
    if times == 0 || len > 1 << 16 { return None }
    let mut out = Vec::new();
    let mut n = 1u32;
    while out.len() < len {
        let mut u = hmac(name, word, &[salt, &n.to_be_bytes()].concat())?;
        let mut t = u.clone();
        for _ in 1..times { u = hmac(name, word, &u)?; for (a, b) in t.iter_mut().zip(&u) { *a ^= b } }
        out.extend(t);
        n += 1;
    }
    out.truncate(len);
    Some(out)
}
pub fn hkdf(name: &str, key: &[u8], salt: &[u8], info: &[u8], len: usize) -> Option<Vec<u8>> {
    let size = digest(name, &[])?.len();
    if len > 255 * size { return None }
    let root = hmac(name, if salt.is_empty() { &[0; 64][..size] } else { salt }, key)?;
    let (mut out, mut last, mut n) = (Vec::new(), vec![], 1u8);
    while out.len() < len { last = hmac(name, &root, &[&last[..], info, &[n]].concat())?; out.extend_from_slice(&last); n = n.wrapping_add(1) }
    out.truncate(len);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hex(s: &str) -> Vec<u8> { let s: String = s.split_whitespace().collect(); (0..s.len() / 2).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap()).collect() }
    #[test]
    fn every_lock_gives_what_its_standard_says() {
        // FIPS 197, apéndice C.
        let text: [u8; 16] = hex("00112233445566778899aabbccddeeff").try_into().unwrap();
        for (n, want) in [(16, "69c4e0d86a7b0430d8cdb78070b4c55a"), (24, "dda97ca4864cdfe06eaf70a0ec0d7191"), (32, "8ea2b7ca516745bfeafc49904b496089")] {
            let a = Aes::new(&(0..n).collect::<Vec<u8>>()).unwrap();
            assert_eq!(a.lock(text).to_vec(), hex(want));
            assert_eq!(a.open(a.lock(text)), text);
        }
        // GCM, casos 2 y 4 de sus autores.
        assert_eq!(gcm(&[0; 16], &[0; 12], &[], &[0; 16], 16, true).unwrap(), hex("0388dace60b6a392f328c2b971b2fe78ab6e47d42cec13bdf53a67b21257bddf"));
        let (k, iv, aad) = (hex("feffe9928665731c6d6a8f9467308308"), hex("cafebabefacedbaddecaf888"), hex("feedfacedeadbeeffeedfacedeadbeefabaddad2"));
        let p = hex("d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39");
        let c = gcm(&k, &iv, &aad, &p, 16, true).unwrap();
        assert_eq!(c, hex("42831ec2217774244b7221b784d0d49ce3aa212f2c02a4e035c17e2329aca12e21d514b25466931c7d8f6a5aac84aa051ba30b396a0aac973d58e0915bc94fbc3221a5db94fae95ae7121a47"));
        assert_eq!(gcm(&k, &iv, &aad, &c, 16, false).unwrap(), p);
        let mut bad = c.clone();
        bad[3] ^= 1;
        assert!(gcm(&k, &iv, &aad, &bad, 16, false).is_none() && gcm(&k, &iv, &[], &c, 16, false).is_none());
        // SP 800-38A: CBC y CTR.
        let k = hex("2b7e151628aed2a6abf7158809cf4f3c");
        let p = hex("6bc1bee22e409f96e93d7e117393172a");
        let c = cbc(&k, &(0..16).collect::<Vec<u8>>(), &p, true).unwrap();
        assert_eq!(c[..16], hex("7649abac8119b246cee98e9b12e9197d"));
        assert_eq!(cbc(&k, &(0..16).collect::<Vec<u8>>(), &c, false).unwrap(), p);
        assert_eq!(ctr(&k, &hex("f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff"), 128, &p).unwrap(), hex("874d6191b620e3261bef6864990db6ce"));
        // RFC 4231, 6070 y 5869.
        assert_eq!(hmac("SHA-256", b"Jefe", b"what do ya want for nothing?").unwrap(), hex("5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"));
        assert_eq!(pbkdf2("SHA-1", b"password", b"salt", 2, 20).unwrap(), hex("ea6c014dc72d6f8ccd1ed92ace1d41f0d8de8957"));
        assert_eq!(pbkdf2("SHA-1", b"password", b"salt", 1, 20).unwrap(), hex("0c60c80f961f0e71f3a9b524af6012062fe037a6"));
        assert_eq!(hkdf("SHA-256", &[0x0b; 22], &hex("000102030405060708090a0b0c"), &hex("f0f1f2f3f4f5f6f7f8f9"), 42).unwrap(), hex("3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865"));
    }
}
