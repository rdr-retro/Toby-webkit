//! Enteros sin límite de tamaño (`10n`): signo y cifras en base 2³².
use std::cmp::Ordering;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct Big { neg: bool, d: Vec<u32> }

fn trim(d: &mut Vec<u32>) { while d.last() == Some(&0) { d.pop(); } }
fn cmp(a: &[u32], b: &[u32]) -> Ordering { a.len().cmp(&b.len()).then_with(|| a.iter().rev().cmp(b.iter().rev())) }
fn plus(a: &[u32], b: &[u32]) -> Vec<u32> {
    let (a, b) = if a.len() < b.len() { (b, a) } else { (a, b) };
    let (mut out, mut c) = (Vec::with_capacity(a.len() + 1), 0u64);
    for (i, x) in a.iter().enumerate() { c += *x as u64 + b.get(i).copied().unwrap_or(0) as u64; out.push(c as u32); c >>= 32 }
    if c > 0 { out.push(c as u32) }
    out
}
fn minus(a: &[u32], b: &[u32]) -> Vec<u32> {
    let (mut out, mut c) = (Vec::with_capacity(a.len()), 0i64);
    for (i, x) in a.iter().enumerate() { let v = *x as i64 - b.get(i).copied().unwrap_or(0) as i64 + c; out.push(v as u32); c = v >> 32 }
    trim(&mut out);
    out
}
fn times(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut out = vec![0u32; a.len() + b.len()];
    for (i, x) in a.iter().enumerate() {
        let mut c = 0u64;
        for (j, y) in b.iter().enumerate() { c += out[i + j] as u64 + *x as u64 * *y as u64; out[i + j] = c as u32; c >>= 32 }
        out[i + b.len()] = c as u32;
    }
    trim(&mut out);
    out
}
fn split(a: &[u32], b: &[u32]) -> (Vec<u32>, Vec<u32>) {
    if cmp(a, b) == Ordering::Less { return (vec![], a.to_vec()) }
    if b.len() == 1 {
        let (mut q, mut r) = (vec![0; a.len()], 0u64);
        for i in (0..a.len()).rev() { r = r << 32 | a[i] as u64; q[i] = (r / b[0] as u64) as u32; r %= b[0] as u64 }
        trim(&mut q);
        let mut r = vec![r as u32];
        trim(&mut r);
        return (q, r);
    }
    // División larga, con el divisor desplazado para que empiece por un bit a uno.
    let s = b[b.len() - 1].leading_zeros();
    let (b, mut a) = (shl(b, s as usize), shl(a, s as usize));
    let n = b.len();
    if a.len() < n + 1 { a.resize(n + 1, 0) } else { a.push(0) }
    let mut q = vec![0u32; a.len() - n];
    for j in (0..a.len() - n).rev() {
        let top = (a[j + n] as u64) << 32 | a[j + n - 1] as u64;
        let (mut qh, mut rh) = (top / b[n - 1] as u64, top % b[n - 1] as u64);
        while qh >> 32 != 0 || qh * b[n - 2] as u64 > (rh << 32 | a[j + n - 2] as u64) { qh -= 1; rh += b[n - 1] as u64; if rh >> 32 != 0 { break } }
        let (mut borrow, mut carry) = (0i64, 0u64);
        for i in 0..n {
            carry += qh * b[i] as u64;
            let v = a[i + j] as i64 - (carry as u32) as i64 + borrow;
            a[i + j] = v as u32; borrow = v >> 32; carry >>= 32;
        }
        let v = a[j + n] as i64 - carry as i64 + borrow;
        a[j + n] = v as u32;
        if v < 0 {
            qh -= 1;
            let mut c = 0u64;
            for i in 0..n { c += a[i + j] as u64 + b[i] as u64; a[i + j] = c as u32; c >>= 32 }
            a[j + n] = a[j + n].wrapping_add(c as u32);
        }
        q[j] = qh as u32;
    }
    trim(&mut q); trim(&mut a);
    (q, shr(&a, s as usize))
}
fn shl(a: &[u32], n: usize) -> Vec<u32> {
    if a.is_empty() { return vec![] }
    let (w, b) = (n / 32, n % 32);
    let mut out = vec![0; w];
    let mut c = 0u64;
    for x in a { c |= (*x as u64) << b; out.push(c as u32); c >>= 32 }
    out.push(c as u32);
    trim(&mut out);
    out
}
fn shr(a: &[u32], n: usize) -> Vec<u32> {
    let (w, b) = (n / 32, n % 32);
    if w >= a.len() { return vec![] }
    let mut out: Vec<u32> = (w..a.len()).map(|i| ((a[i] as u64 | (a.get(i + 1).copied().unwrap_or(0) as u64) << 32) >> b) as u32).collect();
    trim(&mut out);
    out
}

impl Big {
    fn make(neg: bool, mut d: Vec<u32>) -> Big { trim(&mut d); Big { neg: neg && !d.is_empty(), d } }
    pub fn is_zero(&self) -> bool { self.d.is_empty() }
    pub fn is_neg(&self) -> bool { self.neg }
    pub fn small(v: i64) -> Big { let u = v.unsigned_abs(); Big::make(v < 0, vec![u as u32, (u >> 32) as u32]) }
    pub fn unsigned(u: u64) -> Big { Big::make(false, vec![u as u32, (u >> 32) as u32]) }
    pub fn from_f64(n: f64) -> Option<Big> {
        if !n.is_finite() || n.fract() != 0.0 { return None }
        let bits = n.abs().to_bits();
        let (e, m) = ((bits >> 52) as i32, bits & ((1 << 52) - 1) | 1 << 52);
        if e == 0 { return Some(Big::default()) }
        let m = [m as u32, (m >> 32) as u32];
        let e = e - 1075;
        Some(Big::make(n < 0.0, if e >= 0 { shl(&m, e as usize) } else { shr(&m, -e as usize) }))
    }
    pub fn to_f64(&self) -> f64 {
        let n = self.bits();
        if n > 1024 { return if self.neg { f64::NEG_INFINITY } else { f64::INFINITY } }
        let v = if n <= 64 { (self.d.first().copied().unwrap_or(0) as u64 | (self.d.get(1).copied().unwrap_or(0) as u64) << 32) as f64 } else {
            // Se redondea con los 64 bits de arriba y un aviso de si quedaba algo.
            let top = shr(&self.d, n - 64);
            let rest = shl(&top, n - 64) != self.d;
            let t = top[0] as u64 | (top[1] as u64) << 32 | rest as u64;
            t as f64 * 2f64.powi((n - 64) as i32)
        };
        if self.neg { -v } else { v }
    }
    fn bits(&self) -> usize { self.d.last().map_or(0, |t| self.d.len() * 32 - t.leading_zeros() as usize) }
    pub fn low64(&self) -> u64 {
        let u = self.d.first().copied().unwrap_or(0) as u64 | (self.d.get(1).copied().unwrap_or(0) as u64) << 32;
        if self.neg { u.wrapping_neg() } else { u }
    }
    pub fn parse(s: &str) -> Option<Big> {
        let s = s.trim();
        if s.is_empty() { return Some(Big::default()) }
        for (p, r) in [("0x", 16), ("0X", 16), ("0o", 8), ("0O", 8), ("0b", 2), ("0B", 2)] { if let Some(d) = s.strip_prefix(p) { return Big::radix(d, r) } }
        let (neg, d) = match s.strip_prefix('-') { Some(d) => (true, d), None => (false, s.strip_prefix('+').unwrap_or(s)) };
        Big::radix(d, 10).map(|b| Big::make(neg, b.d))
    }
    fn radix(s: &str, r: u32) -> Option<Big> {
        if s.is_empty() { return None }
        let mut d: Vec<u32> = vec![];
        for c in s.chars() {
            let mut carry = c.to_digit(r)? as u64;
            for x in &mut d { carry += *x as u64 * r as u64; *x = carry as u32; carry >>= 32 }
            if carry > 0 { d.push(carry as u32) }
        }
        Some(Big::make(false, d))
    }
    pub fn text(&self, r: u32) -> String {
        if self.d.is_empty() { return "0".into() }
        let (mut d, mut out) = (self.d.clone(), Vec::new());
        // De nueve en nueve cifras (o las que quepan) para no dividir tanto.
        let (mut step, mut n) = (r as u64, 1);
        while step * (r as u64) < 1 << 32 { step *= r as u64; n += 1 }
        while !d.is_empty() {
            let mut c = 0u64;
            for x in d.iter_mut().rev() { c = c << 32 | *x as u64; *x = (c / step) as u32; c %= step }
            trim(&mut d);
            for _ in 0..n { if d.is_empty() && c == 0 { break } out.push(std::char::from_digit((c % r as u64) as u32, r).unwrap_or('0')); c /= r as u64 }
        }
        if self.neg { out.push('-') }
        out.iter().rev().collect()
    }
    pub fn neg(&self) -> Big { Big::make(!self.neg, self.d.clone()) }
    pub fn add(&self, o: &Big) -> Big {
        if self.neg == o.neg { return Big::make(self.neg, plus(&self.d, &o.d)) }
        match cmp(&self.d, &o.d) { Ordering::Less => Big::make(o.neg, minus(&o.d, &self.d)), _ => Big::make(self.neg, minus(&self.d, &o.d)) }
    }
    pub fn sub(&self, o: &Big) -> Big { self.add(&o.neg()) }
    pub fn mul(&self, o: &Big) -> Big { Big::make(self.neg != o.neg, times(&self.d, &o.d)) }
    pub fn div(&self, o: &Big) -> Option<Big> { (!o.is_zero()).then(|| Big::make(self.neg != o.neg, split(&self.d, &o.d).0)) }
    pub fn rem(&self, o: &Big) -> Option<Big> { (!o.is_zero()).then(|| Big::make(self.neg, split(&self.d, &o.d).1)) }
    pub fn pow(&self, o: &Big) -> Option<Big> {
        if o.neg { return None }
        let mut e = if o.d.len() > 1 { if self.d.len() == 1 && self.d[0] == 1 || self.is_zero() { o.d[0] as u64 & 1 | 2 } else { return None } } else { o.d.first().copied().unwrap_or(0) as u64 };
        if self.bits() as u64 * e > 1 << 26 { return None }
        let (mut b, mut r) = (self.clone(), Big::small(1));
        while e > 0 { if e & 1 == 1 { r = r.mul(&b) } e >>= 1; if e > 0 { b = b.mul(&b) } }
        Some(r)
    }
    pub fn shift(&self, n: &Big, left: bool) -> Option<Big> {
        let left = left != n.neg;
        let n = if n.d.len() > 1 { if left && !self.is_zero() { return None } usize::MAX } else { n.d.first().copied().unwrap_or(0) as usize };
        if left { return (n < 1 << 26).then(|| Big::make(self.neg, shl(&self.d, n))) }
        let q = shr(&self.d, n);
        let lost = self.neg && (n >= self.bits() || shl(&q, n) != self.d);
        let r = Big::make(self.neg, q);
        Some(if lost { r.sub(&Big::small(1)) } else { r })
    }
    /// Operación bit a bit en complemento a dos.
    pub fn bits_op(&self, o: &Big, f: fn(u32, u32) -> u32) -> Big {
        let n = self.d.len().max(o.d.len()) + 1;
        let two = |b: &Big| -> Vec<u32> {
            let mut d = b.d.clone();
            d.resize(n, 0);
            if b.neg { let mut c = 1u64; for x in &mut d { c += !*x as u64; *x = c as u32; c >>= 32 } }
            d
        };
        let mut d: Vec<u32> = two(self).iter().zip(two(o)).map(|(a, b)| f(*a, b)).collect();
        let neg = d[n - 1] >> 31 == 1;
        if neg { let mut c = 1u64; for x in &mut d { c += !*x as u64; *x = c as u32; c >>= 32 } }
        Big::make(neg, d)
    }
    /// Los `n` bits de abajo, con signo o sin él.
    pub fn wrap(&self, n: usize, signed: bool) -> Big {
        if n == 0 { return Big::default() }
        let m = Big::make(false, shl(&[1], n));
        let mut r = self.rem(&m).unwrap_or_default();
        if r.neg { r = r.add(&m) }
        if signed && r.bits() == n { r = r.sub(&m) }
        r
    }
    pub fn order(&self, o: &Big) -> Ordering {
        match (self.neg, o.neg) { (false, true) => Ordering::Greater, (true, false) => Ordering::Less, (false, false) => cmp(&self.d, &o.d), _ => cmp(&o.d, &self.d) }
    }
}
