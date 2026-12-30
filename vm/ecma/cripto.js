// `crypto.subtle`. Se carga la primera vez que alguien lo pide. AES, HMAC y las
// claves derivadas las hace `crypt.rs`; los números grandes van aquí.
(function(H, F, DOMException, bytesOf, joined){
'use strict';
var secret = Symbol('interno');
function fail(n, m){ throw new DOMException(m || 'The operation failed for an operation-specific reason', n); }
class CryptoKey { constructor(k, type, algorithm, extractable, usages, data){ if (k !== secret) throw new TypeError('Illegal constructor'); Object.defineProperty(this, F, { value: data }); this.type = type; this.extractable = extractable; this.algorithm = algorithm; this.usages = usages; } }
Object.defineProperty(CryptoKey.prototype, Symbol.toStringTag, { configurable: true, value: 'CryptoKey' });
var NAMES = ['AES-GCM', 'AES-CBC', 'AES-CTR', 'HMAC', 'PBKDF2', 'HKDF', 'RSA-OAEP', 'RSASSA-PKCS1-v1_5', 'RSA-PSS', 'ECDH', 'ECDSA', 'SHA-1', 'SHA-256', 'SHA-384', 'SHA-512'];
function algo(a){ var n = String(a && typeof a === 'object' ? a.name : a).toUpperCase(), f = NAMES.find(function(x){ return x.toUpperCase() === n; }); if (!f) fail('NotSupportedError', 'Unrecognized name.'); return f; }
function hash(h, d){ var r = H.digest(h, d); if (!r) fail('NotSupportedError', 'Unrecognized name.'); return r; }
function sizeOf(h){ return { 'SHA-1': 20, 'SHA-256': 32, 'SHA-384': 48, 'SHA-512': 64 }[h]; }
function got(r){ if (!r) fail('OperationError'); return r; }
var copy = function(d){ return bytesOf(d).slice(); };
function same(a, b){ if (a.length !== b.length) return false; for (var i = 0, x = 0; i < a.length; i++) x |= a[i] ^ b[i]; return x === 0; }
function key(type, a, x, u, data){ return new CryptoKey(secret, type, a, !!x, Array.from(u || []), data); }
function may(k, u, a){ if (!(k instanceof CryptoKey)) throw new TypeError("parameter is not of type 'CryptoKey'."); if (a && k.algorithm.name !== a) fail('InvalidAccessError', 'key.algorithm does not match that of operation'); if (!k.usages.includes(u)) fail('InvalidAccessError', 'key.usages does not permit this operation'); }

// --- Números grandes ---
function big(b){ var s = ''; for (var i = 0; i < b.length; i++) s += (b[i] + 256).toString(16).slice(1); return s ? BigInt('0x' + s) : 0n; }
function small(n, len){ var s = n.toString(16), o = new Uint8Array(len); s = s.padStart(len * 2, '0'); if (s.length > len * 2) fail('OperationError'); for (var i = 0; i < len; i++) o[i] = parseInt(s.slice(i * 2, i * 2 + 2), 16); return o; }
function power(b, e, m){ var r = 1n; b %= m; for (; e > 0n; e >>= 1n) { if (e & 1n) r = r * b % m; b = b * b % m; } return r; }
function inverse(a, m){ var r = m, s = ((a % m) + m) % m, x = 0n, y = 1n; while (s > 1n) { var q = r / s; [r, s] = [s, r - q * s]; [x, y] = [y, x - q * y]; } if (s !== 1n) fail('OperationError'); return ((y % m) + m) % m; }
function chance(n){ var b = new Uint8Array(n); H.randomBytes(b); return b; }
function b64(b){ var s = ''; for (var i = 0; i < b.length; i++) s += String.fromCharCode(b[i]); return btoa(s).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, ''); }
function unb64(s){ return Uint8Array.from(atob(String(s).replace(/-/g, '+').replace(/_/g, '/')), function(c){ return c.charCodeAt(0); }); }
var trim = function(n){ var h = n.toString(16); return small(n, Math.ceil(h.length / 2)); };

// --- DER: cada cosa con su tipo y su medida delante ---
function der(b){ var at = 0; return { left: function(){ return at < b.length; }, next: function(tag){ var t = b[at++], n = b[at++]; if (n & 128) { var c = n & 127; n = 0; while (c--) n = n * 256 + b[at++]; } if (t === undefined || tag !== undefined && t !== tag || !(at + n <= b.length)) fail('DataError'); var r = b.subarray(at, at + n); at += n; return r; } }; }
function tlv(t){ var p = Array.prototype.slice.call(arguments, 1), b = joined(p), n = b.length, l = n < 128 ? [n] : n < 256 ? [129, n] : [130, n >> 8, n & 255]; return joined([Uint8Array.from([t].concat(l)), b]); }
function whole(n){ var b = trim(n); return tlv(2, b[0] & 128 ? joined([new Uint8Array(1), b]) : b); }
var RSA = Uint8Array.from([42, 134, 72, 134, 247, 13, 1, 1, 1]), EC = Uint8Array.from([42, 134, 72, 206, 61, 2, 1]);

// --- Curvas: y² = x³ - 3x + b ---
function curve(id, bits, oid, p, n, b, x, y){ return { id: id, len: Math.ceil(bits / 8), oid: Uint8Array.from(oid), p: BigInt(p), n: BigInt(n), b: BigInt(b), g: [BigInt(x), BigInt(y)] }; }
var CURVES = [
  curve('P-256', 256, [42, 134, 72, 206, 61, 3, 1, 7], '0xffffffff00000001000000000000000000000000ffffffffffffffffffffffff', '0xffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551', '0x5ac635d8aa3a93e7b3ebbd55769886bc651d06b0cc53b0f63bce3c3e27d2604b', '0x6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296', '0x4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5'),
  curve('P-384', 384, [43, 129, 4, 0, 34], '0xfffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffeffffffff0000000000000000ffffffff', '0xffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc52973', '0xb3312fa7e23ee7e4988e056be3f82d19181d9c6efe8141120314088f5013875ac656398d8a2ed19d2a85c8edd3ec2aef', '0xaa87ca22be8b05378eb1c71ef320ad746e1d3b628ba79b9859f741e082542a385502f25dbf55296c3a545e3872760ab7', '0x3617de4a96262c6f5d9e98bf9292dc29f8f41dbd289a147ce9da3113b5f0b8c00a60b1ce1d7e819d7a431d7c90ea0e5f'),
];
function curveOf(id){ return CURVES.find(function(c){ return c.id === id; }) || fail('NotSupportedError', 'Unrecognized namedCurve'); }
function on(c, q){ return q[0] < c.p && q[1] < c.p && (q[1] * q[1] - q[0] * q[0] * q[0] + 3n * q[0] - c.b) % c.p === 0n; }
function mod(a, p){ a %= p; return a < 0n ? a + p : a; }
function twice(c, [x, y, z]){ var p = c.p; if (!z) return [0n, 1n, 0n]; var d = mod(z * z, p), g = y * y % p, b = x * g % p, a = 3n * (x - d) * (x + d) % p, X = mod(a * a - 8n * b, p); return [X, mod(a * (4n * b - X) - 8n * g * g, p), mod((y + z) * (y + z) - g - d, p)]; }
function plus(c, P, Q){ var p = c.p; if (!P[2]) return Q; if (!Q[2]) return P; var a = P[2] * P[2] % p, b = Q[2] * Q[2] % p, u = P[0] * b % p, v = Q[0] * a % p, s = P[1] * Q[2] % p * b % p, t = Q[1] * P[2] % p * a % p, h = mod(v - u, p), r = mod(t - s, p); if (!h) return r ? [0n, 1n, 0n] : twice(c, P); var i = h * h % p, j = h * i % p, w = u * i % p, X = mod(r * r - j - 2n * w, p); return [X, mod(r * (w - X) - s * j, p), h * P[2] % p * Q[2] % p]; }
function many(c, k, q){ var r = [0n, 1n, 0n], a = [q[0], q[1], 1n], b = k.toString(2); for (var i = 0; i < b.length; i++) { r = twice(c, r); if (b[i] === '1') r = plus(c, r, a); } return r; }
function flat(c, r){ if (!r[2]) fail('OperationError'); var i = inverse(r[2], c.p), j = i * i % c.p; return [r[0] * j % c.p, r[1] * j % c.p * i % c.p]; }
function point(c, b){ if (b.length !== 2 * c.len + 1 || b[0] !== 4) fail('DataError'); var q = [big(b.subarray(1, c.len + 1)), big(b.subarray(c.len + 1))]; if (!on(c, q)) fail('DataError'); return q; }
function written(c, q){ return joined([Uint8Array.of(4), small(q[0], c.len), small(q[1], c.len)]); }
function pick(c){ var k; do { k = big(chance(c.len)); } while (k < 1n || k >= c.n); return k; }
function short(c, h){ var e = big(h), x = h.length * 8 - c.len * 8; return x > 0 ? e >> BigInt(x) : e; }

// --- RSA ---
function mask(h, seed, len){ var l = [], n = 0; for (var i = 0; n < len; i++) { var b = hash(h, joined([seed, Uint8Array.of(i >>> 24, i >>> 16, i >>> 8, i)])); l.push(b); n += b.length; } return joined(l).subarray(0, len); }
function xor(a, b){ return a.map(function(v, i){ return v ^ b[i]; }); }
var MARKS = { 'SHA-1': [48, 33, 48, 9, 6, 5, 43, 14, 3, 2, 26, 5, 0, 4, 20], 'SHA-256': [48, 49, 48, 13, 6, 9, 96, 134, 72, 1, 101, 3, 4, 2, 1, 5, 0, 4, 32], 'SHA-384': [48, 65, 48, 13, 6, 9, 96, 134, 72, 1, 101, 3, 4, 2, 2, 5, 0, 4, 48], 'SHA-512': [48, 81, 48, 13, 6, 9, 96, 134, 72, 1, 101, 3, 4, 2, 3, 5, 0, 4, 64] };
function padded(h, d, len){ var t = joined([Uint8Array.from(MARKS[h]), hash(h, d)]); if (len < t.length + 11) fail('OperationError'); return joined([Uint8Array.of(0, 1), new Uint8Array(len - t.length - 3).fill(255), new Uint8Array(1), t]); }
function rsaLen(k){ return Math.ceil(k[F].n.toString(2).length / 8); }
function rsa(k, m){ var r = k[F]; if (m >= r.n) fail('OperationError'); return power(m, r.d === undefined ? r.e : r.d, r.n); }

var tool = {
  digest(a, d){ return hash(algo(a), copy(d)); },
  importKey(f, k, a, x, u){
    var n = algo(a), h = a && a.hash ? algo(a.hash) : undefined; u = Array.from(u || []);
    if (f === 'jwk' ? !k || typeof k !== 'object' || k instanceof ArrayBuffer || ArrayBuffer.isView(k) : typeof k === 'string' || !k) throw new TypeError('Key data must be a BufferSource for non-JWK formats');
    if (/^AES|HMAC|PBKDF2|HKDF/.test(n)) {
      var b; if (f === 'raw') b = copy(k); else if (f === 'jwk' && k.kty === 'oct') b = unb64(k.k); else fail('NotSupportedError', 'Unsupported import key format for algorithm');
      if (/^AES/.test(n)) { if (![16, 24, 32].includes(b.length)) fail('DataError', 'AES key data must be 128 or 256 bits'); return key('secret', { name: n, length: b.length * 8 }, x, u, b); }
      if (n === 'HMAC') { if (!b.length) fail('DataError'); return key('secret', { name: n, hash: { name: h }, length: b.length * 8 }, x, u, b); }
      if (x) fail('SyntaxError', n + ' extractable must be false'); return key('secret', { name: n }, false, u, b); }
    if (/^RSA/.test(n)) {
      var r; if (f === 'spki') { var s = der(der(copy(k)).next(48)), w = der(s.next(48)); if (!same(w.next(6), RSA)) fail('DataError'); s = der(der(s.next(3).subarray(1)).next(48)); r = { n: big(s.next(2)), e: big(s.next(2)) }; }
      else if (f === 'pkcs8') { s = der(der(copy(k)).next(48)); s.next(2); if (!same(der(s.next(48)).next(6), RSA)) fail('DataError'); s = der(der(s.next(4)).next(48)); s.next(2); var l = []; while (s.left() && l.length < 8) l.push(big(s.next(2))); r = { n: l[0], e: l[1], d: l[2], rest: l.slice(3) }; }
      else if (f === 'jwk' && k.kty === 'RSA') { r = { n: big(unb64(k.n)), e: big(unb64(k.e)) }; if (k.d) { r.d = big(unb64(k.d)); r.rest = ['p', 'q', 'dp', 'dq', 'qi'].map(function(i){ return k[i] ? big(unb64(k[i])) : 0n; }); } }
      else fail('NotSupportedError', 'Unsupported import key format for algorithm');
      return key(r.d === undefined ? 'public' : 'private', { name: n, modulusLength: r.n.toString(2).length, publicExponent: trim(r.e), hash: { name: h } }, x || r.d === undefined, u, r); }
    if (/^EC/.test(n)) {
      var c = curveOf(a.namedCurve), q, d;
      if (f === 'raw') q = point(c, copy(k)); else if (f === 'spki') { s = der(der(copy(k)).next(48)); w = der(s.next(48)); if (!same(w.next(6), EC) || !same(w.next(6), c.oid)) fail('DataError'); q = point(c, s.next(3).subarray(1)); }
      else if (f === 'pkcs8') { s = der(der(copy(k)).next(48)); s.next(2); w = der(s.next(48)); if (!same(w.next(6), EC) || !same(w.next(6), c.oid)) fail('DataError'); s = der(der(s.next(4)).next(48)); s.next(2); d = big(s.next(4)); }
      else if (f === 'jwk' && k.kty === 'EC' && k.crv === c.id) { if (k.d) d = big(unb64(k.d)); q = [big(unb64(k.x)), big(unb64(k.y))]; if (!on(c, q)) fail('DataError'); } else fail('DataError');
      if (d !== undefined && (d < 1n || d >= c.n)) fail('DataError'); if (!q) q = flat(c, many(c, d, c.g));
      return key(d === undefined ? 'public' : 'private', { name: n, namedCurve: c.id }, x || d === undefined, u, { c: c, q: q, d: d }); }
    fail('NotSupportedError'); },
  exportKey(f, k){
    if (!(k instanceof CryptoKey)) throw new TypeError("parameter is not of type 'CryptoKey'."); if (!k.extractable) fail('InvalidAccessError', 'key is not extractable');
    var r = k[F], n = k.algorithm.name, o = { key_ops: k.usages.slice(), ext: true }, no = function(){ fail('NotSupportedError', 'Unsupported export key format for algorithm'); };
    if (k.type === 'secret') { if (f === 'raw') return r.slice(); if (f !== 'jwk') no(); return Object.assign({ kty: 'oct', k: b64(r), alg: n === 'HMAC' ? 'HS' + k.algorithm.hash.name.slice(4) : 'A' + r.length * 8 + n.slice(4) }, o); }
    if (r.c) { var c = r.c, id = tlv(48, tlv(6, EC), tlv(6, c.oid)), w = written(c, r.q);
      if (f === 'raw' && k.type === 'public') return w; if (f === 'spki' && k.type === 'public') return tlv(48, id, tlv(3, new Uint8Array(1), w));
      if (f === 'pkcs8' && k.type === 'private') return tlv(48, whole(0n), id, tlv(4, tlv(48, whole(1n), tlv(4, small(r.d, c.len)), tlv(161, tlv(3, new Uint8Array(1), w)))));
      if (f !== 'jwk') no(); return Object.assign({ kty: 'EC', crv: c.id, x: b64(small(r.q[0], c.len)), y: b64(small(r.q[1], c.len)) }, r.d === undefined ? {} : { d: b64(small(r.d, c.len)) }, o); }
    id = tlv(48, tlv(6, RSA), tlv(5));
    if (f === 'spki' && k.type === 'public') return tlv(48, id, tlv(3, new Uint8Array(1), tlv(48, whole(r.n), whole(r.e))));
    if (f === 'pkcs8' && k.type === 'private') return tlv(48, whole(0n), id, tlv(4, tlv.apply(null, [48, whole(0n), whole(r.n), whole(r.e), whole(r.d)].concat(r.rest.map(whole)))));
    if (f !== 'jwk') no(); var j = Object.assign({ kty: 'RSA', n: b64(trim(r.n)), e: b64(trim(r.e)) }, o); if (r.d !== undefined) { j.d = b64(trim(r.d)); ['p', 'q', 'dp', 'dq', 'qi'].forEach(function(i, x){ j[i] = b64(trim(r.rest[x])); }); } return j; },
  generateKey(a, x, u){
    var n = algo(a); u = Array.from(u || []); if (!u.length) fail('SyntaxError', 'Usages cannot be empty when creating a key.');
    if (/^AES/.test(n)) { if (![128, 192, 256].includes(a.length)) fail('OperationError', 'AES key length must be 128 or 256 bits'); return key('secret', { name: n, length: a.length }, x, u, chance(a.length / 8)); }
    if (n === 'HMAC') { var h = algo(a.hash), l = a.length || (/384|512/.test(h) ? 1024 : 512); return key('secret', { name: n, hash: { name: h }, length: l }, x, u, chance(l / 8)); }
    if (/^EC/.test(n)) { var c = curveOf(a.namedCurve), d = pick(c), q = flat(c, many(c, d, c.g)), A = { name: n, namedCurve: c.id }, open = u.filter(function(v){ return v === 'verify'; }); return { publicKey: key('public', A, true, open, { c: c, q: q }), privateKey: key('private', A, x, u.filter(function(v){ return v !== 'verify'; }), { c: c, q: q, d: d }) }; }
    fail('NotSupportedError'); },
  encrypt(a, k, d){ may(k, 'encrypt', algo(a)); return lock(a, k, copy(d)); },
  decrypt(a, k, d){ may(k, 'decrypt', algo(a)); return open(a, k, copy(d)); },
  sign(a, k, d){ var n = algo(a); may(k, 'sign', n); return sign(a, n, k, copy(d)); },
  verify(a, k, s, d){ var n = algo(a); may(k, 'verify', n); s = copy(s); d = copy(d);
    if (n === 'HMAC') return same(H.crypt('hmac', k.algorithm.hash.name, k[F], d), s);
    if (n === 'ECDSA') { var c = k[F].c, r = big(s.subarray(0, c.len)), t = big(s.subarray(c.len)); if (s.length !== 2 * c.len || r < 1n || t < 1n || r >= c.n || t >= c.n) return false; var w = inverse(t, c.n), e = short(c, hash(algo(a.hash), d)), p = plus(c, many(c, e * w % c.n, c.g), many(c, r * w % c.n, k[F].q)); return !!p[2] && flat(c, p)[0] % c.n === r; }
    var l = rsaLen(k), v = big(s), h = k.algorithm.hash.name; if (s.length !== l || v >= k[F].n) return false; var m = small(rsa(k, v), l);
    if (n === 'RSASSA-PKCS1-v1_5') return same(m, padded(h, d, l)); if (n !== 'RSA-PSS') fail('NotSupportedError');
    var bits = k[F].n.toString(2).length - 1, em = m.subarray(l - Math.ceil(bits / 8)), z = sizeOf(h), sl = a.saltLength, dl = em.length - z - 1; if (em[em.length - 1] !== 188 || dl < sl + 1) return false; var H1 = em.subarray(dl, dl + z), db = xor(em.subarray(0, dl), mask(h, H1, dl)); db[0] &= 255 >> 8 * em.length - bits; for (var i = 0; i < dl - sl - 1; i++) if (db[i]) return false; if (db[dl - sl - 1] !== 1) return false; return same(H1, hash(h, joined([new Uint8Array(8), hash(h, d), db.subarray(dl - sl)]))); },
  deriveBits(a, k, n){ may(k, 'deriveBits', algo(a)); return derive(a, k, n); },
  deriveKey(a, k, t, x, u){ may(k, 'deriveKey', algo(a)); var n = algo(t), l = /^AES/.test(n) ? t.length : n === 'HMAC' ? t.length || (/384|512/.test(algo(t.hash)) ? 1024 : 512) : null; return tool.importKey('raw', derive(a, k, l), t, x, u); },
  wrapKey(f, k, w, a){ may(w, 'wrapKey', algo(a)); var b = tool.exportKey(f, k); return lock(a, w, f === 'jwk' ? H.utf8(JSON.stringify(b)) : b); },
  unwrapKey(f, d, w, a, t, x, u){ may(w, 'unwrapKey', algo(a)); var b = open(a, w, copy(d)); return tool.importKey(f, f === 'jwk' ? JSON.parse(new TextDecoder().decode(b)) : b, t, x, u); }
};
function lock(a, k, d){ var n = k.algorithm.name;
  if (n === 'AES-GCM') return got(H.crypt('gcm', true, k[F], copy(a.iv), d, a.additionalData === undefined ? new Uint8Array(0) : copy(a.additionalData), a.tagLength === undefined ? 128 : a.tagLength));
  if (n === 'AES-CBC') { if (bytesOf(a.iv).length !== 16) fail('OperationError', 'algorithm.iv must contain exactly 16 bytes'); return got(H.crypt('cbc', true, k[F], copy(a.iv), d)); } if (n === 'AES-CTR') return got(H.crypt('ctr', true, k[F], copy(a.counter), d, a.length));
  if (n !== 'RSA-OAEP') fail('NotSupportedError'); var h = k.algorithm.hash.name, z = sizeOf(h), l = rsaLen(k); if (k.type !== 'public') fail('InvalidAccessError'); if (d.length > l - 2 * z - 2) fail('OperationError');
  var seed = chance(z), db = joined([hash(h, a.label === undefined ? new Uint8Array(0) : copy(a.label)), new Uint8Array(l - d.length - 2 * z - 2), Uint8Array.of(1), d]); db = xor(db, mask(h, seed, db.length)); return small(rsa(k, big(joined([new Uint8Array(1), xor(seed, mask(h, db, z)), db]))), l); }
function open(a, k, d){ var n = k.algorithm.name;
  if (n === 'AES-GCM') return got(H.crypt('gcm', false, k[F], copy(a.iv), d, a.additionalData === undefined ? new Uint8Array(0) : copy(a.additionalData), a.tagLength === undefined ? 128 : a.tagLength));
  if (n === 'AES-CBC') return got(H.crypt('cbc', false, k[F], copy(a.iv), d)); if (n === 'AES-CTR') return got(H.crypt('ctr', false, k[F], copy(a.counter), d, a.length));
  if (n !== 'RSA-OAEP') fail('NotSupportedError'); var h = k.algorithm.hash.name, z = sizeOf(h), l = rsaLen(k); if (d.length !== l || l < 2 * z + 2) fail('OperationError');
  var m = small(rsa(k, big(d)), l), db = m.subarray(z + 1), seed = xor(m.subarray(1, z + 1), mask(h, db, z)); db = xor(db, mask(h, seed, db.length)); var i = z; while (i < db.length && db[i] === 0) i++; if (m[0] || db[i] !== 1 || !same(db.subarray(0, z), hash(h, a.label === undefined ? new Uint8Array(0) : copy(a.label)))) fail('OperationError'); return db.slice(i + 1); }
function sign(a, n, k, d){
  if (n === 'HMAC') return got(H.crypt('hmac', k.algorithm.hash.name, k[F], d));
  if (n === 'ECDSA') { var c = k[F].c, e = short(c, hash(algo(a.hash), d)); for (;;) { var t = pick(c), r = flat(c, many(c, t, c.g))[0] % c.n, s = inverse(t, c.n) * (e + r * k[F].d) % c.n; if (r && s) return joined([small(r, c.len), small(s, c.len)]); } }
  var l = rsaLen(k), h = k.algorithm.hash.name; if (n === 'RSASSA-PKCS1-v1_5') return small(rsa(k, big(padded(h, d, l))), l); if (n !== 'RSA-PSS') fail('NotSupportedError');
  var bits = k[F].n.toString(2).length - 1, m = Math.ceil(bits / 8), salt = chance(a.saltLength), H1 = hash(h, joined([new Uint8Array(8), hash(h, d), salt])), dl = m - H1.length - 1; if (dl < salt.length + 1) fail('OperationError'); var db = joined([new Uint8Array(dl - salt.length - 1), Uint8Array.of(1), salt]); db = xor(db, mask(h, H1, dl)); db[0] &= 255 >> 8 * m - bits; return small(rsa(k, big(joined([db, H1, Uint8Array.of(188)]))), l); }
function derive(a, k, n){ var name = k.algorithm.name;
  if (name === 'ECDH') { var c = k[F].c, p = a.public; if (!(p instanceof CryptoKey) || p.type !== 'public' || p.algorithm.namedCurve !== c.id) fail('InvalidAccessError'); var z = small(flat(c, many(c, k[F].d, p[F].q))[0], c.len); if (n === null || n === undefined) return z; if (n > z.length * 8) fail('OperationError'); return z.slice(0, Math.ceil(n / 8)); }
  if (!n || n % 8) fail('OperationError', 'The length provided is not valid'); var h = algo(a.hash);
  if (name === 'PBKDF2') return got(H.crypt('pbkdf2', h, k[F], copy(a.salt), a.iterations, n / 8)); if (name === 'HKDF') return got(H.crypt('hkdf', h, k[F], copy(a.salt), copy(a.info), n / 8)); fail('NotSupportedError'); }

class SubtleCrypto { constructor(k){ if (k !== secret) throw new TypeError('Illegal constructor'); } }
Object.keys(tool).forEach(function(k){ Object.defineProperty(SubtleCrypto.prototype, k, { configurable: true, enumerable: true, writable: true, value: { [k](){ var a = arguments; return new Promise(function(ok){ var r = tool[k].apply(null, a); ok(r instanceof Uint8Array ? r.buffer.byteLength === r.length ? r.buffer : r.slice().buffer : r); }); } }[k] }); });
Object.defineProperty(SubtleCrypto.prototype, Symbol.toStringTag, { configurable: true, value: 'SubtleCrypto' });
return { subtle: new SubtleCrypto(secret), SubtleCrypto: SubtleCrypto, CryptoKey: CryptoKey };
})
