// IndexedDB. Se carga al nombrarla. Todo está en una lista ordenada de textos que
// lleva `page.rs`, una por sitio; aquí se decide qué es cada uno:
//   d␀base                        su versión, almacenes e índices
//   r␀base␀almacén␀clave          un valor
//   i␀base␀almacén␀índice␀clave␀principal   la clave principal, para buscar
(function(H, F, G, hide, DOMException, EventTarget, Event, structuredClone, setTimeout, Blob, File, bytesOf){
'use strict';
var secret = Symbol('interno'), Z = '\0', END = '\u{10ffff}';
function guard(k){ if (k !== secret) throw new TypeError('Illegal constructor'); }
function bad(n, m){ return new DOMException(m, n); }
function handlers(C, l){ l.forEach(function(n){ var K = Symbol(n); Object.defineProperty(C.prototype, 'on' + n, { configurable: true, enumerable: true, get: function(){ return this[K] || null; }, set: function(f){ if (this[K]) this.removeEventListener(n, this[K]); this[K] = typeof f === 'function' ? f : null; if (this[K]) this.addEventListener(n, this[K]); } }); }); }
function names(l){ l = l.slice().sort(); l.item = function(i){ return l[i] === undefined ? null : l[i]; }; l.contains = function(s){ return l.includes(String(s)); }; ['item', 'contains'].forEach(function(k){ Object.defineProperty(l, k, { enumerable: false }); }); return l; }

// --- Claves: número < fecha < texto < bytes < lista --------------------------
var room = new DataView(new ArrayBuffer(8));
function hex(n, w){ return n.toString(16).padStart(w, '0'); }
function real(n){ if (n === 0) n = 0; room.setFloat64(0, n); var a = room.getUint32(0), b = room.getUint32(4); if (a >>> 31) { a = ~a >>> 0; b = ~b >>> 0; } else a = (a | 0x80000000) >>> 0; return hex(a, 8) + hex(b, 8); }
function unreal(s){ var a = parseInt(s.slice(0, 8), 16), b = parseInt(s.slice(8), 16); if (a >>> 31) a = a & 0x7fffffff; else { a = ~a >>> 0; b = ~b >>> 0; } room.setUint32(0, a); room.setUint32(4, b); return room.getFloat64(0); }
function enc(k, seen){
  if (typeof k === 'number' && k === k) return 'n' + real(k);
  if (k instanceof Date && !isNaN(+k)) return 'o' + real(+k);
  if (typeof k === 'string') return 'p' + k.replace(/[\0\x01]/g, function(c){ return c === '\0' ? '\x01\x01' : '\x01\x02'; });
  if (k instanceof ArrayBuffer || ArrayBuffer.isView(k)) return 'q' + Array.from(bytesOf(k), function(b){ return hex(b, 2); }).join('');
  if (Array.isArray(k)) { seen = seen || []; if (seen.includes(k) || seen.length > 60) return null; seen.push(k); var out = 'r'; for (var i = 0; i < k.length; i++) { var e = enc(k[i], seen); if (e === null) return null; out += e.replace(/[\x02\x03]/g, function(c){ return '\x03' + (c === '\x02' ? '\x04' : '\x05'); }) + '\x02'; } seen.pop(); return out; }
  return null;
}
function dec(s){
  var r = s.slice(1);
  switch (s[0]) {
    case 'n': return unreal(r); case 'o': return new Date(unreal(r));
    case 'p': return r.replace(/\x01([\x01\x02])/g, function(_, c){ return c === '\x01' ? '\0' : '\x01'; });
    case 'q': return Uint8Array.from(r.match(/../g) || [], function(x){ return parseInt(x, 16); }).buffer;
    default: return r.split('\x02').slice(0, -1).map(function(e){ return dec(e.replace(/\x03([\x04\x05])/g, function(_, c){ return c === '\x04' ? '\x02' : '\x03'; })); });
  }
}
function keyOf(k, f){ var e = enc(k); if (e === null) throw bad('DataError', "Failed to execute '" + f + "': The parameter is not a valid key."); return e; }
class IDBKeyRange {
  constructor(k, a, b, x, y){ guard(k); hide(this, F, { a: a, b: b }); this.lowerOpen = !!x; this.upperOpen = !!y; Object.freeze(this); }
  get lower(){ return this[F].a === null ? undefined : dec(this[F].a); } get upper(){ return this[F].b === null ? undefined : dec(this[F].b); }
  includes(k){ return within(this, keyOf(k, 'includes')); }
  static only(k){ var e = keyOf(k, 'only'); return new IDBKeyRange(secret, e, e); }
  static lowerBound(k, o){ return new IDBKeyRange(secret, keyOf(k, 'lowerBound'), null, o, true); }
  static upperBound(k, o){ return new IDBKeyRange(secret, null, keyOf(k, 'upperBound'), true, o); }
  static bound(a, b, x, y){ a = keyOf(a, 'bound'); b = keyOf(b, 'bound'); if (a > b || a === b && (x || y)) throw bad('DataError', "Failed to execute 'bound' on 'IDBKeyRange': The lower key is greater than the upper key."); return new IDBKeyRange(secret, a, b, x, y); }
}
function within(r, e){ var a = r[F].a, b = r[F].b; return (a === null || (r.lowerOpen ? e > a : e >= a)) && (b === null || (r.upperOpen ? e < b : e <= b)); }
var WHOLE = new IDBKeyRange(secret, null, null, true, true);
function rangeOf(q, f, need){ if (q === undefined || q === null) { if (need) throw bad('DataError', "Failed to execute '" + f + "': No key or key range specified."); return WHOLE; } return q instanceof IDBKeyRange ? q : IDBKeyRange.only(q); }

// --- Valores: con sus clases y sus vueltas -----------------------------------
var KINDS = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, Float32Array, Float64Array, BigInt64Array, BigUint64Array];
function b64(b){ var s = ''; for (var i = 0; i < b.length; i += 8192) s += String.fromCharCode.apply(null, b.subarray(i, i + 8192)); return H.b64(s); }
function un64(s){ var t = H.unb64(s), b = new Uint8Array(t.length); for (var i = 0; i < b.length; i++) b[i] = t.charCodeAt(i); return b; }
function save(v){
  var seen = new Map(), list = [];
  function put(v){
    switch (typeof v) { case 'undefined': return ['u']; case 'boolean': case 'string': return v; case 'number': return v === v && Math.abs(v) !== Infinity && !Object.is(v, -0) ? v : ['n', String(Object.is(v, -0) ? '-0' : v)]; case 'bigint': return ['i', String(v)]; case 'function': case 'symbol': throw bad('DataCloneError', 'The object could not be cloned.'); }
    if (v === null) return null;
    if (seen.has(v)) return ['@', seen.get(v)];
    var at = list.length, k; seen.set(v, at); list.push(0);
    if (Array.isArray(v)) { var a = []; for (var i = 0; i < v.length; i++) a.push(i in v ? put(v[i]) : ['h']); k = ['a', a]; }
    else if (v instanceof Date) k = ['d', isNaN(+v) ? null : +v];
    else if (v instanceof RegExp) k = ['r', v.source, v.flags];
    else if (v instanceof Map) k = ['m', Array.from(v, function(e){ return [put(e[0]), put(e[1])]; })];
    else if (v instanceof Set) k = ['s', Array.from(v, put)];
    else if (v instanceof ArrayBuffer) k = ['b', b64(new Uint8Array(v))];
    else if (v instanceof DataView) k = ['v', put(v.buffer), v.byteOffset, v.byteLength];
    else if (ArrayBuffer.isView(v)) k = ['t', KINDS.findIndex(function(K){ return v instanceof K; }), put(v.buffer), v.byteOffset, v.length];
    else if (v instanceof Blob) k = ['B', b64(bytesOf(v)), v.type, v instanceof File ? v.name : null, v.lastModified];
    else if (v instanceof Error) k = ['e', v.name, v.message];
    else if (v instanceof String || v instanceof Number || v instanceof Boolean) k = ['p', v.valueOf()];
    else k = ['o', Object.keys(v).map(function(p){ return [p, put(v[p])]; })];
    list[at] = k; return ['@', at];
  }
  var top = put(v); return JSON.stringify([top, list]);
}
function load(s){
  var d = JSON.parse(s), list = d[1], made = [];
  function get(x){ if (!Array.isArray(x)) return x; switch (x[0]) { case 'u': case 'h': return undefined; case 'n': return x[1] === '-0' ? -0 : Number(x[1]); case 'i': return BigInt(x[1]); } var i = x[1]; if (i in made) return made[i]; var k = list[i], o;
    switch (k[0]) {
      case 'a': o = made[i] = new Array(k[1].length); k[1].forEach(function(e, n){ if (!(Array.isArray(e) && e[0] === 'h')) o[n] = get(e); }); return o;
      case 'd': return made[i] = new Date(k[1] === null ? NaN : k[1]); case 'r': return made[i] = new RegExp(k[1], k[2]);
      case 'm': o = made[i] = new Map(); k[1].forEach(function(e){ o.set(get(e[0]), get(e[1])); }); return o; case 's': o = made[i] = new Set(); k[1].forEach(function(e){ o.add(get(e)); }); return o;
      case 'b': return made[i] = un64(k[1]).buffer; case 'v': return made[i] = new DataView(get(k[1]), k[2], k[3]); case 't': return made[i] = new KINDS[k[1]](get(k[2]), k[3], k[4]);
      case 'B': return made[i] = k[3] === null ? new Blob([un64(k[1])], { type: k[2] }) : new File([un64(k[1])], k[3], { type: k[2], lastModified: k[4] });
      case 'e': o = made[i] = new (typeof G[k[1]] === 'function' && /Error$/.test(k[1]) ? G[k[1]] : Error)(k[2]); return o; case 'p': return made[i] = Object(k[1]);
      default: o = made[i] = {}; k[1].forEach(function(e){ Object.defineProperty(o, e[0], { configurable: true, enumerable: true, writable: true, value: get(e[1]) }); }); return o;
    } }
  return get(d[0]);
}
// Lo que hay en `a.b.c` de un valor; una lista de caminos da una lista.
function pick(v, p){ if (Array.isArray(p)) { var l = p.map(function(x){ return pick(v, x); }); return l.includes(undefined) ? undefined : l; } if (p === '') return v; return p.split('.').reduce(function(o, k){ return o === undefined || o === null ? undefined : typeof o === 'string' && k === 'length' ? o.length : Object.prototype.hasOwnProperty.call(Object(o), k) || o instanceof Blob ? o[k] : undefined; }, v); }
function pathOk(p){ return Array.isArray(p) ? p.length > 0 && p.every(function(x){ return typeof x === 'string' && pathOk(x); }) : p === '' || /^[\p{L}$_][\p{L}\p{N}$_]*(\.[\p{L}$_][\p{L}\p{N}$_]*)*$/u.test(p); }

// --- Peticiones y transacciones ----------------------------------------------
class IDBRequest extends EventTarget {
  constructor(k, s, t){ super(); guard(k); hide(this, F, { s: s, t: t, on: 'pending', r: undefined, e: null }); }
  get source(){ return this[F].s; } get transaction(){ return this[F].t; } get readyState(){ return this[F].on; }
  get result(){ if (this[F].on === 'pending') throw bad('InvalidStateError', "Failed to read the 'result' property from 'IDBRequest': The request has not finished."); return this[F].r; }
  get error(){ if (this[F].on === 'pending') throw bad('InvalidStateError', "Failed to read the 'error' property from 'IDBRequest': The request has not finished."); return this[F].e; }
}
handlers(IDBRequest, ['success', 'error']);
class IDBOpenDBRequest extends IDBRequest {} handlers(IDBOpenDBRequest, ['blocked', 'upgradeneeded']);
class IDBVersionChangeEvent extends Event { constructor(t, o){ super(t, o); this.oldVersion = o && o.oldVersion || 0; this.newVersion = o && o.newVersion !== undefined ? o.newVersion : null; } }
function send(to, e, target){ if (target) Object.defineProperty(e, 'target', { configurable: true, value: target }); return to.dispatchEvent(e); }
var going = [];
class IDBTransaction extends EventTarget {
  constructor(k, db, scope, mode){ super(); guard(k); hide(this, F, { db: db, scope: scope, mode: mode, on: 'active', q: [], undo: [], err: null, busy: false }); going.push(this); later(this); }
  get db(){ return this[F].db; } get mode(){ return this[F].mode; } get objectStoreNames(){ return names(this[F].mode === 'versionchange' ? Object.keys(this[F].db[F].d.stores) : this[F].scope); } get error(){ return this[F].err; } get durability(){ return 'default'; }
  objectStore(n){ n = String(n); if (this[F].on === 'done') throw bad('InvalidStateError', "Failed to execute 'objectStore' on 'IDBTransaction': The transaction has finished."); if (!this.objectStoreNames.contains(n)) throw bad('NotFoundError', "Failed to execute 'objectStore' on 'IDBTransaction': The specified object store was not found."); return new IDBObjectStore(secret, this, n); }
  abort(){ if (this[F].on === 'done') throw bad('InvalidStateError', "Failed to execute 'abort' on 'IDBTransaction': The transaction has finished."); quit(this, null); }
  commit(){ var d = this[F]; if (d.on !== 'active') throw bad('InvalidStateError', "Failed to execute 'commit' on 'IDBTransaction': The transaction is not active."); d.on = 'committing'; }
}
handlers(IDBTransaction, ['complete', 'error', 'abort']);
function later(t){ setTimeout(function(){ step(t); }, 0); }
// Dos que escriben en lo mismo van una detrás de otra, por orden de llegada.
function waits(t){ var d = t[F]; return going.some(function(o){ var x = o[F]; return o !== t && going.indexOf(o) < going.indexOf(t) && x.db[F].n === d.db[F].n && (x.mode !== 'readonly' || d.mode !== 'readonly') && (x.mode === 'versionchange' || d.mode === 'versionchange' || x.scope.some(function(s){ return d.scope.includes(s); })); }); }
function step(t){
  var d = t[F]; if (d.on === 'done') return;
  if (waits(t)) { d.held = true; return; }
  var job = d.q.shift();
  if (!job) { end(t); return; }
  var r = job.r, q = r[F], ok = true, from = d.undo.length;
  // Una petición que falla no deja nada a medias.
  try { q.r = job.f(); q.e = null; } catch (x) { ok = false; revert(d, from); q.r = undefined; q.e = x instanceof DOMException ? x : bad('UnknownError', String(x)); }
  q.on = 'done';
  if (ok) send(r, new Event('success'));
  else { var e = new Event('error', { bubbles: true, cancelable: true }), keep = !send(r, e); if (!keep) { send(t, new Event('error', { bubbles: true }), r); send(d.db, new Event('error', { bubbles: true }), r); if (d.on !== 'done') { quit(t, q.e); return; } } }
  if (d.on !== 'done') later(t);
}
function free(t){ going = going.filter(function(o){ return o !== t; }); going.forEach(function(o){ if (o[F].held && !waits(o)) { o[F].held = false; later(o); } }); }
function end(t){ var d = t[F]; d.on = 'done'; d.undo = []; free(t); if (d.done) d.done(true); send(t, new Event('complete')); }
function quit(t, err){
  var d = t[F]; d.on = 'done'; d.err = err;
  revert(d, 0); if (d.back) d.db[F].d = d.back;
  var q = d.q; d.q = [];
  setTimeout(function(){ q.forEach(function(j){ j.r[F].on = 'done'; j.r[F].e = bad('AbortError', 'The transaction was aborted, so the request cannot be fulfilled.'); send(j.r, new Event('error', { bubbles: true, cancelable: true })); }); send(t, new Event('abort', { bubbles: true })); send(d.db, new Event('abort', { bubbles: true }), t); free(t); if (d.done) d.done(false); }, 0);
}
function revert(d, from){ for (var i = d.undo.length - 1; i >= from; i--) H.base('put', d.undo[i][0], d.undo[i][1]); d.undo.length = from; }
function write(t, k, v){ var old = H.base('put', k, v); if (old === false) throw bad('QuotaExceededError', 'The current transaction exceeded its quota limitations.'); t[F].undo.push([k, old]); }
function ask(t, s, f){ if (t[F].on !== 'active') throw bad(t[F].on === 'done' ? 'TransactionInactiveError' : 'InvalidStateError', 'The transaction has finished.'); var r = new IDBRequest(secret, s, t); t[F].q.push({ r: r, f: f }); return r; }
function writes(t, f){ if (t[F].mode === 'readonly') throw bad('ReadOnlyError', "Failed to execute '" + f + "' on 'IDBObjectStore': The transaction is read-only."); }

// --- Almacenes e índices -----------------------------------------------------
// Filas de un tramo, en orden: [clave, texto].
function rows(pre, r, back, most){ var a = r[F].a, b = r[F].b; return H.base('range', pre + (a === null ? '' : a), pre + (b === null ? END : b + (r.upperOpen ? '' : Z + END)), most === undefined ? -1 : most, !!back).map(function(x){ return [x[0].slice(pre.length), x[1]]; }).filter(function(x){ return within(r, x[0].split(Z)[0]); }); }
class IDBObjectStore {
  constructor(k, t, n){ guard(k); var db = t[F].db; hide(this, F, { t: t, n: n, db: db, pre: 'r' + Z + db.name + Z + n + Z }); }
  get name(){ return this[F].n; } get transaction(){ return this[F].t; } get keyPath(){ var p = info(this).path; return Array.isArray(p) ? p.slice() : p; } get autoIncrement(){ return info(this).auto; } get indexNames(){ return names(Object.keys(info(this).indexes)); }
  add(v, k){ return store(this, v, k, arguments.length > 1, true); } put(v, k){ return store(this, v, k, arguments.length > 1, false); }
  get(q){ var me = this, r = rangeOf(q, 'get', true); return ask(me[F].t, me, function(){ var l = first(me[F].pre, r); return l ? load(l[1]) : undefined; }); }
  getKey(q){ var me = this, r = rangeOf(q, 'getKey', true); return ask(me[F].t, me, function(){ var l = first(me[F].pre, r); return l ? dec(l[0]) : undefined; }); }
  getAll(q, n){ var me = this, r = rangeOf(q, 'getAll'); return ask(me[F].t, me, function(){ return cut(rows(me[F].pre, r), n).map(function(x){ return load(x[1]); }); }); }
  getAllKeys(q, n){ var me = this, r = rangeOf(q, 'getAllKeys'); return ask(me[F].t, me, function(){ return cut(rows(me[F].pre, r), n).map(function(x){ return dec(x[0]); }); }); }
  count(q){ var me = this, r = rangeOf(q, 'count'); return ask(me[F].t, me, function(){ return rows(me[F].pre, r).length; }); }
  delete(q){ writes(this[F].t, 'delete'); var me = this, r = rangeOf(q, 'delete', true); return ask(me[F].t, me, function(){ rows(me[F].pre, r).forEach(function(x){ drop(me, x[0], x[1]); }); }); }
  clear(){ writes(this[F].t, 'clear'); var me = this; return ask(me[F].t, me, function(){ wipe(me[F].t, me[F].pre); wipe(me[F].t, 'i' + Z + me[F].db.name + Z + me[F].n + Z); }); }
  openCursor(q, d){ return cursor(this, this, rangeOf(q, 'openCursor'), d, true); } openKeyCursor(q, d){ return cursor(this, this, rangeOf(q, 'openKeyCursor'), d, false); }
  index(n){ n = String(n); if (!info(this).indexes[n]) throw bad('NotFoundError', "Failed to execute 'index' on 'IDBObjectStore': The specified index was not found."); return new IDBIndex(secret, this, n); }
  createIndex(n, p, o){ change(this[F].t, 'createIndex'); n = String(n); p = Array.isArray(p) ? p.map(String) : String(p); o = o || {}; var i = info(this), me = this; if (i.indexes[n]) throw bad('ConstraintError', "Failed to execute 'createIndex' on 'IDBObjectStore': An index with the specified name already exists."); if (!pathOk(p)) throw bad('SyntaxError', "Failed to execute 'createIndex' on 'IDBObjectStore': The keyPath argument contains an invalid key path."); i.indexes[n] = { path: p, unique: !!o.unique, multi: !!o.multiEntry }; note(this[F].db, this[F].t); var x = new IDBIndex(secret, this, n); ask(this[F].t, x, function(){ rows(me[F].pre, WHOLE).forEach(function(r){ inscribe(me, n, i.indexes[n], load(r[1]), r[0]); }); }); return x; }
  deleteIndex(n){ change(this[F].t, 'deleteIndex'); n = String(n); if (!info(this).indexes[n]) throw bad('NotFoundError', "Failed to execute 'deleteIndex' on 'IDBObjectStore': The specified index was not found."); delete info(this).indexes[n]; note(this[F].db, this[F].t); wipe(this[F].t, 'i' + Z + this[F].db.name + Z + this[F].n + Z + n + Z); }
}
function first(pre, r){ var l = rows(pre, r, false, r.lowerOpen && r[F].a !== null ? undefined : 1); return l[0]; }
function cut(l, n){ return n ? l.slice(0, n >>> 0) : l; }
function info(s){ var i = s[F].db[F].d.stores[s[F].n]; if (!i) throw bad('InvalidStateError', 'The object store has been deleted.'); return i; }
function change(t, f){ if (t[F].mode !== 'versionchange') throw bad('InvalidStateError', "Failed to execute '" + f + "': The database is not running a version change transaction."); if (t[F].on !== 'active') throw bad('TransactionInactiveError', 'The transaction is not active.'); }
function note(db, t){ write(t, 'd' + Z + db.name, JSON.stringify(db[F].d)); }
function wipe(t, pre){ H.base('range', pre, pre + END, -1, false).forEach(function(x){ write(t, x[0], null); }); }
function drop(s, k, text){ write(s[F].t, s[F].pre + k, null); var i = info(s).indexes, l = Object.keys(i); if (!l.length) return; var v = load(text); l.forEach(function(n){ marks(i[n], v).forEach(function(m){ write(s[F].t, 'i' + Z + s[F].db.name + Z + s[F].n + Z + n + Z + m + Z + k, null); }); }); }
function marks(x, v){ var k = pick(v, x.path); if (k === undefined) return []; if (x.multi && Array.isArray(k)) return Array.from(new Set(k.map(function(e){ return enc(e); }).filter(function(e){ return e !== null; }))); var e = enc(k); return e === null ? [] : [e]; }
function inscribe(s, n, x, v, k){ var pre = 'i' + Z + s[F].db.name + Z + s[F].n + Z + n + Z; marks(x, v).forEach(function(m){ if (x.unique && H.base('range', pre + m + Z, pre + m + Z + END, 2, false).some(function(r){ return r[0].slice(pre.length + m.length + 1) !== k; })) throw bad('ConstraintError', "Unable to add key to index '" + n + "': at least one key does not satisfy the uniqueness requirements."); write(s[F].t, pre + m + Z + k, ''); }); }
function store(s, v, k, given, fresh){
  var f = fresh ? 'add' : 'put', t = s[F].t, i = info(s), auto = false, e = null; writes(t, f);
  if (t[F].on !== 'active') throw bad('TransactionInactiveError', "Failed to execute '" + f + "' on 'IDBObjectStore': The transaction is not active.");
  v = structuredClone(v); given = given && k !== undefined;
  if (i.path !== null) { if (given) throw bad('DataError', "Failed to execute '" + f + "' on 'IDBObjectStore': The object store uses in-line keys and the key parameter was provided."); k = pick(v, i.path); if (k === undefined) { if (!i.auto) throw bad('DataError', "Failed to execute '" + f + "' on 'IDBObjectStore': Evaluating the object store's key path did not yield a value."); if (v === null || typeof v !== 'object') throw bad('DataError', 'A generated key could not be inserted into the value.'); auto = true; } else e = keyOf(k, f); }
  else if (given) e = keyOf(k, f); else if (i.auto) auto = true; else throw bad('DataError', "Failed to execute '" + f + "' on 'IDBObjectStore': The object store uses out-of-line keys and has no key generator and the key parameter was not provided.");
  return ask(t, s, function(){
    if (auto) { if (i.next > 9007199254740992) throw bad('ConstraintError', 'The key generator has reached its maximum value.'); k = i.next++; note(s[F].db, t); if (i.path !== null) { var o = v, l = i.path.split('.'); l.slice(0, -1).forEach(function(p){ o = o[p] = Object(o[p] === undefined ? {} : o[p]); }); o[l[l.length - 1]] = k; } e = enc(k); }
    else if (i.auto && typeof k === 'number' && k >= i.next) { i.next = Math.floor(k) + 1; note(s[F].db, t); }
    var old = H.base('get', s[F].pre + e);
    if (old !== null) { if (fresh) throw bad('ConstraintError', 'Key already exists in the object store.'); drop(s, e, old); }
    var text = save(v); write(t, s[F].pre + e, text);
    Object.keys(i.indexes).forEach(function(n){ inscribe(s, n, i.indexes[n], v, e); });
    return dec(e);
  });
}
class IDBIndex {
  constructor(k, s, n){ guard(k); hide(this, F, { s: s, n: n, pre: 'i' + Z + s[F].db.name + Z + s[F].n + Z + n + Z }); }
  get name(){ return this[F].n; } get objectStore(){ return this[F].s; } get keyPath(){ var p = info(this[F].s).indexes[this[F].n].path; return Array.isArray(p) ? p.slice() : p; } get unique(){ return info(this[F].s).indexes[this[F].n].unique; } get multiEntry(){ return info(this[F].s).indexes[this[F].n].multi; }
  get(q){ var me = this, r = rangeOf(q, 'get', true); return ask(me[F].s[F].t, me, function(){ var l = hits(me, r)[0]; return l ? value(me[F].s, l[1]) : undefined; }); }
  getKey(q){ var me = this, r = rangeOf(q, 'getKey', true); return ask(me[F].s[F].t, me, function(){ var l = hits(me, r)[0]; return l ? dec(l[1]) : undefined; }); }
  getAll(q, n){ var me = this, r = rangeOf(q, 'getAll'); return ask(me[F].s[F].t, me, function(){ return cut(hits(me, r), n).map(function(l){ return value(me[F].s, l[1]); }); }); }
  getAllKeys(q, n){ var me = this, r = rangeOf(q, 'getAllKeys'); return ask(me[F].s[F].t, me, function(){ return cut(hits(me, r), n).map(function(l){ return dec(l[1]); }); }); }
  count(q){ var me = this, r = rangeOf(q, 'count'); return ask(me[F].s[F].t, me, function(){ return hits(me, r).length; }); }
  openCursor(q, d){ return cursor(this, this[F].s, rangeOf(q, 'openCursor'), d, true); } openKeyCursor(q, d){ return cursor(this, this[F].s, rangeOf(q, 'openKeyCursor'), d, false); }
}
// De un índice: [clave del índice, clave principal].
function hits(x, r){ return rows(x[F].pre, r).map(function(l){ var i = l[0].indexOf(Z); return [l[0].slice(0, i), l[0].slice(i + 1)]; }); }
function value(s, k){ var t = H.base('get', s[F].pre + k); return t === null ? undefined : load(t); }
class IDBCursor {
  constructor(k, d){ guard(k); hide(this, F, d); }
  get source(){ return this[F].x; } get direction(){ return this[F].d; } get key(){ return dec(this[F].at[0]); } get primaryKey(){ return dec(this[F].at[1]); } get request(){ return this[F].r; }
  continue(k){ var e = k === undefined ? null : keyOf(k, 'continue'); move(this, 1, e); } advance(n){ n = n >>> 0; if (!n) throw new TypeError("Failed to execute 'advance' on 'IDBCursor': A count argument with value 0 (zero) was supplied, must be greater than 0."); move(this, n, null); }
  continuePrimaryKey(k, p){ move(this, 1, keyOf(k, 'continuePrimaryKey'), keyOf(p, 'continuePrimaryKey')); }
  update(v){ var d = this[F]; writes(d.s[F].t, 'update'); return info(d.s).path !== null ? d.s.put(v) : d.s.put(v, dec(d.at[1])); }
  delete(){ var d = this[F]; writes(d.s[F].t, 'delete'); return d.s.delete(dec(d.at[1])); }
}
class IDBCursorWithValue extends IDBCursor { get value(){ var d = this[F]; if (!('v' in d)) d.v = value(d.s, d.at[1]); return d.v; } }
function cursor(x, s, r, d, full){ d = d === undefined ? 'next' : String(d); if (!/^(next|prev)(unique)?$/.test(d)) throw new TypeError("The provided value '" + d + "' is not a valid enum value of type IDBCursorDirection."); var q = ask(s[F].t, x, function(){ return seek({ x: x, s: s, g: r, d: d, full: full, r: q }, null, 1, null); }); return q; }
// La siguiente fila desde donde está. Se vuelve a mirar cada vez: puede haber
// cambiado algo entre medias.
function seek(c, at, n, to, p){
  var back = c.d[0] === 'p', one = /unique$/.test(c.d), l = c.x instanceof IDBIndex ? hits(c.x, c.g) : rows(c.x[F].pre, c.g).map(function(r){ return [r[0], r[0]]; });
  if (one && c.x instanceof IDBIndex) l = l.filter(function(r, i){ return !i || l[i - 1][0] !== r[0]; });
  if (back) l.reverse();
  function past(a, b){ return back ? a < b : a > b; }
  if (at) l = l.filter(function(r){ return past(r[0], at[0]) || !one && r[0] === at[0] && past(r[1], at[1]); });
  if (to) l = l.filter(function(r){ return !past(to, r[0]) && (p === undefined || r[0] !== to || !past(p, r[1])); });
  var got = l[n - 1]; if (!got) return null;
  return new (c.full ? IDBCursorWithValue : IDBCursor)(secret, Object.assign({}, c, { at: got }));
}
function move(c, n, to, p){ var d = c[F], t = d.s[F].t; if (t[F].on !== 'active') throw bad('TransactionInactiveError', "Failed to execute 'continue' on 'IDBCursor': The transaction is not active."); if (d.gone) throw bad('InvalidStateError', "Failed to execute 'continue' on 'IDBCursor': The cursor is being iterated or has iterated past its end."); if (to && (d.d[0] === 'p' ? to >= d.at[0] : to <= d.at[0]) && p === undefined) throw bad('DataError', "Failed to execute 'continue' on 'IDBCursor': The parameter is not past this cursor's position."); d.gone = true; d.r[F].on = 'pending'; t[F].q.push({ r: d.r, f: function(){ var x = seek({ x: d.x, s: d.s, g: d.g, d: d.d, full: d.full, r: d.r }, d.at, n, to, p); if (!x) return null; delete d.v; d.at = x[F].at; d.gone = false; return c; } }); }

// --- La base -----------------------------------------------------------------
var opened = [];
class IDBDatabase extends EventTarget {
  constructor(k, n, d){ super(); guard(k); hide(this, F, { n: n, d: d, closed: false, up: null }); opened.push(this); }
  get name(){ return this[F].n; } get version(){ return this[F].d.version; } get objectStoreNames(){ return names(Object.keys(this[F].d.stores)); }
  transaction(l, m){ var d = this[F]; l = typeof l === 'string' ? [l] : Array.from(l, String); m = m === undefined ? 'readonly' : String(m); if (d.closed || d.up) throw bad('InvalidStateError', "Failed to execute 'transaction' on 'IDBDatabase': " + (d.up ? 'A version change transaction is running.' : 'The database connection is closing.')); if (!l.length) throw bad('InvalidAccessError', "Failed to execute 'transaction' on 'IDBDatabase': The storeNames parameter is empty."); if (!/^(readonly|readwrite)$/.test(m)) throw new TypeError("Failed to execute 'transaction' on 'IDBDatabase': The mode provided ('" + m + "') is not one of 'readonly' or 'readwrite'."); fresh(this); l.forEach(function(n){ if (!d.d.stores[n]) throw bad('NotFoundError', "Failed to execute 'transaction' on 'IDBDatabase': One of the specified object stores was not found."); }); return new IDBTransaction(secret, this, Array.from(new Set(l)), m); }
  createObjectStore(n, o){ var t = this[F].up; if (!t) throw bad('InvalidStateError', "Failed to execute 'createObjectStore' on 'IDBDatabase': The database is not running a version change transaction."); n = String(n); o = o || {}; var p = o.keyPath === undefined || o.keyPath === null ? null : Array.isArray(o.keyPath) ? o.keyPath.map(String) : String(o.keyPath); if (p !== null && !pathOk(p)) throw bad('SyntaxError', "Failed to execute 'createObjectStore' on 'IDBDatabase': The keyPath option is not a valid key path."); if (this[F].d.stores[n]) throw bad('ConstraintError', "Failed to execute 'createObjectStore' on 'IDBDatabase': An object store with the specified name already exists."); if (o.autoIncrement && (p === '' || Array.isArray(p))) throw bad('InvalidAccessError', 'The autoIncrement option was set but the keyPath option was empty or an array.'); this[F].d.stores[n] = { path: p, auto: !!o.autoIncrement, next: 1, indexes: {} }; note(this, t); return new IDBObjectStore(secret, t, n); }
  deleteObjectStore(n){ var t = this[F].up; if (!t) throw bad('InvalidStateError', "Failed to execute 'deleteObjectStore' on 'IDBDatabase': The database is not running a version change transaction."); n = String(n); if (!this[F].d.stores[n]) throw bad('NotFoundError', "Failed to execute 'deleteObjectStore' on 'IDBDatabase': The specified object store was not found."); delete this[F].d.stores[n]; note(this, t); wipe(t, 'r' + Z + this.name + Z + n + Z); wipe(t, 'i' + Z + this.name + Z + n + Z); }
  close(){ if (this[F].closed) return; this[F].closed = true; var me = this; opened = opened.filter(function(d){ return d !== me; }); }
}
handlers(IDBDatabase, ['abort', 'close', 'error', 'versionchange']);
function read(n){ var t = H.base('get', 'd' + Z + n); return t === null ? null : JSON.parse(t); }
// Otra ventana del mismo sitio puede haber gastado números.
function fresh(db){ var d = read(db.name); if (d && !going.some(function(t){ return t[F].db === db && t[F].mode !== 'readonly'; })) db[F].d = d; }
var line = Promise.resolve();
// Abrir y borrar van por turno. Antes de cambiar de versión, las demás se cierran.
function alone(n, r, v){ var old = read(n), others = function(){ return opened.filter(function(d){ return d.name === n; }); }; others().forEach(function(d){ d.dispatchEvent(new IDBVersionChangeEvent('versionchange', { oldVersion: old ? old.version : 0, newVersion: v })); }); return new Promise(function(ok){ setTimeout(function(){ if (!others().length) return ok(); r.dispatchEvent(new IDBVersionChangeEvent('blocked', { oldVersion: old ? old.version : 0, newVersion: v })); (function wait(){ if (others().length) setTimeout(wait, 30); else ok(); })(); }, 0); }); }
function done(r, v, e){ r[F].on = 'done'; r[F].r = v; r[F].e = e || null; r[F].t = null; send(r, new Event(e ? 'error' : 'success', e ? { bubbles: true, cancelable: true } : undefined)); }
class IDBFactory {
  constructor(k){ guard(k); }
  open(n, v){ n = String(n); if (v !== undefined) { v = Number(v); if (!(v >= 1 && v <= 9007199254740991)) throw new TypeError("Failed to execute 'open' on 'IDBFactory': The version provided must not be 0."); v = Math.floor(v); } var r = new IDBOpenDBRequest(secret, null, null);
    if (!H.base('allowed')) { setTimeout(function(){ done(r, undefined, bad('SecurityError', 'access to the Indexed Database API is denied in this context.')); }, 0); return r; }
    line = line.then(async function(){
      var old = read(n), want = v === undefined ? old ? old.version : 1 : v;
      if (old && want < old.version) { done(r, undefined, bad('VersionError', 'The requested version (' + want + ') is less than the existing version (' + old.version + ').')); return; }
      if (old && want === old.version) { await new Promise(function(ok){ setTimeout(ok, 0); }); done(r, new IDBDatabase(secret, n, old)); return; }
      await alone(n, r, want);
      var from = old ? old.version : 0, db = new IDBDatabase(secret, n, old ? JSON.parse(JSON.stringify(old)) : { version: 0, stores: {} }), t = new IDBTransaction(secret, db, [], 'versionchange');
      t[F].back = old || { version: 0, stores: {} }; db[F].up = t; db[F].d.version = want; note(db, t); r[F].on = 'done'; r[F].r = db; r[F].t = t;
      var fine = await new Promise(function(ok){ t[F].done = ok; r.dispatchEvent(new IDBVersionChangeEvent('upgradeneeded', { oldVersion: from, newVersion: want })); });
      db[F].up = null; await new Promise(function(ok){ setTimeout(ok, 0); });
      if (!fine) { db.close(); done(r, undefined, t.error || bad('AbortError', 'The transaction was aborted.')); } else if (db[F].closed) done(r, undefined, bad('AbortError', 'The connection was closed.')); else done(r, db);
    }).catch(H.report); return r; }
  deleteDatabase(n){ n = String(n); var r = new IDBOpenDBRequest(secret, null, null); line = line.then(async function(){ await alone(n, r, null); var old = read(n); H.base('put', 'd' + Z + n, null); ['r', 'i'].forEach(function(k){ var p = k + Z + n + Z; H.base('range', p, p + END, -1, false).forEach(function(x){ H.base('put', x[0], null); }); }); r[F].on = 'done'; r[F].r = undefined; r.dispatchEvent(new IDBVersionChangeEvent('success', { oldVersion: old ? old.version : 0, newVersion: null })); }).catch(H.report); return r; }
  databases(){ return Promise.resolve(H.base('range', 'd' + Z, 'd' + Z + END, -1, false).map(function(x){ return { name: x[0].slice(2), version: JSON.parse(x[1]).version }; })); }
  cmp(a, b){ a = keyOf(a, 'cmp'); b = keyOf(b, 'cmp'); return a < b ? -1 : a > b ? 1 : 0; }
}
var out = { IDBFactory, IDBDatabase, IDBTransaction, IDBObjectStore, IDBIndex, IDBCursor, IDBCursorWithValue, IDBKeyRange, IDBRequest, IDBOpenDBRequest, IDBVersionChangeEvent };
Object.keys(out).forEach(function(k){ Object.defineProperty(out[k].prototype, Symbol.toStringTag, { configurable: true, value: k }); });
return { classes: out, indexedDB: new IDBFactory(secret) };
})
