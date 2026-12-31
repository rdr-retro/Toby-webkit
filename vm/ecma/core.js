(function(H){
  'use strict';
  // Añade métodos como los de serie: no salen al listar.
  function add(to, from){ Reflect.ownKeys(from).forEach_(function(k){ var d = Object.getOwnPropertyDescriptor(from, k); d.enumerable = false; Object.defineProperty(to, k, d); }); }
  Object.defineProperty(Array.prototype, 'forEach_', { configurable: true, value: function(f){ for (var i = 0; i < this.length; i++) f(this[i]); } });
  function fn(f){ if (typeof f !== 'function') throw new TypeError(String(typeof f === 'symbol' ? 'symbol' : f) + ' is not a function'); return f; }
  function obj(v){ if (v === null || v === undefined) throw new TypeError('Array.prototype method called on null or undefined'); return Object(v); }
  function len(o){ var n = Math.trunc(Number(o.length)); return n > 0 ? Math.min(n, 9007199254740991) : 0; }
  function species(o, n){
    if (!Array.isArray(o)) return new Array(n);
    var c = o.constructor;
    if (c === Array || c === undefined) return new Array(n);
    if (c !== null && typeof c === 'object' || typeof c === 'function') { c = c[Symbol.species]; if (c === null || c === undefined) return new Array(n); }
    return new c(n);
  }
  var put = H.put;

  // Lo mismo sirve para listas y para listas de números.
  var shared = {
    forEach(f, t){ var o = obj(this), n = len(o); fn(f); for (var i = 0; i < n; i++) if (i in o) f.call(t, o[i], i, o); },
    some(f, t){ var o = obj(this), n = len(o); fn(f); for (var i = 0; i < n; i++) if (i in o && f.call(t, o[i], i, o)) return true; return false; },
    every(f, t){ var o = obj(this), n = len(o); fn(f); for (var i = 0; i < n; i++) if (i in o && !f.call(t, o[i], i, o)) return false; return true; },
    find(f, t){ var o = obj(this), n = len(o); fn(f); for (var i = 0; i < n; i++) { var v = o[i]; if (f.call(t, v, i, o)) return v; } },
    findIndex(f, t){ var o = obj(this), n = len(o); fn(f); for (var i = 0; i < n; i++) if (f.call(t, o[i], i, o)) return i; return -1; },
    findLast(f, t){ var o = obj(this); fn(f); for (var i = len(o) - 1; i >= 0; i--) { var v = o[i]; if (f.call(t, v, i, o)) return v; } },
    findLastIndex(f, t){ var o = obj(this); fn(f); for (var i = len(o) - 1; i >= 0; i--) if (f.call(t, o[i], i, o)) return i; return -1; },
    reduce(f, a){ var o = obj(this), n = len(o), i = 0; fn(f); if (arguments.length < 2) { while (i < n && !(i in o)) i++; if (i >= n) throw new TypeError('Reduce of empty array with no initial value'); a = o[i++]; } for (; i < n; i++) if (i in o) a = f(a, o[i], i, o); return a; },
    reduceRight(f, a){ var o = obj(this), i = len(o) - 1; fn(f); if (arguments.length < 2) { while (i >= 0 && !(i in o)) i--; if (i < 0) throw new TypeError('Reduce of empty array with no initial value'); a = o[i--]; } for (; i >= 0; i--) if (i in o) a = f(a, o[i], i, o); return a; },
    at(i){ var o = obj(this), n = len(o); i = Math.trunc(i) || 0; return o[i < 0 ? n + i : i]; },
    copyWithin(to, from, end){ var o = obj(this), n = len(o); function r(v, d){ if (v === undefined) return d; v = Math.trunc(v) || 0; return v < 0 ? Math.max(n + v, 0) : Math.min(v, n); } to = r(to, 0); from = r(from, 0); end = r(end, n); var c = Math.min(end - from, n - to), t = []; for (var i = 0; i < c; i++) t.push(o[from + i]); for (i = 0; i < c; i++) o[to + i] = t[i]; return o; }
  };
  add(Array.prototype, shared);
  add(Array.prototype, {
    map(f, t){ var o = obj(this), n = len(o); fn(f); var r = species(o, n); for (var i = 0; i < n; i++) if (i in o) put(r, i, f.call(t, o[i], i, o)); return r; },
    filter(f, t){ var o = obj(this), n = len(o), c = 0; fn(f); var r = species(o, 0); for (var i = 0; i < n; i++) if (i in o) { var v = o[i]; if (f.call(t, v, i, o)) put(r, c++, v); } return r; },
    flat(d){ d = d === undefined ? 1 : Math.trunc(d) || 0; var r = []; (function go(o, d){ for (var i = 0, n = len(o); i < n; i++) if (i in o) { var v = o[i]; if (d > 0 && Array.isArray(v)) go(v, d - 1); else r.push(v); } })(obj(this), d); return r; },
    flatMap(f, t){ var o = obj(this), n = len(o), r = []; fn(f); for (var i = 0; i < n; i++) if (i in o) { var v = f.call(t, o[i], i, o); if (Array.isArray(v)) for (var j = 0; j < v.length; j++) { if (j in v) r.push(v[j]); } else r.push(v); } return r; },
    toReversed(){ return Array.from(obj(this)).reverse(); },
    toSorted(f){ if (f !== undefined) fn(f); return Array.from(obj(this)).sort(f); },
    toSpliced(){ var r = Array.from(obj(this)); r.splice.apply(r, arguments); return r; },
    with(i, v){ var r = Array.from(obj(this)); i = Math.trunc(i) || 0; if (i < 0) i += r.length; if (i < 0 || i >= r.length) throw new RangeError('Invalid index : ' + i); r[i] = v; return r; }
  });
  delete Array.prototype.forEach_;
  Object.defineProperty(Array.prototype, Symbol.unscopables, { configurable: true, value: Object.assign(Object.create(null), { at: true, copyWithin: true, entries: true, fill: true, find: true, findIndex: true, findLast: true, findLastIndex: true, flat: true, flatMap: true, includes: true, keys: true, toReversed: true, toSorted: true, toSpliced: true, values: true }) });
  var each = Array.prototype.forEach;
  add = function(to, from){ each.call(Reflect.ownKeys(from), function(k){ var d = Object.getOwnPropertyDescriptor(from, k); d.enumerable = false; Object.defineProperty(to, k, d); }); };
  function self(c){ var g = { get [Symbol.species](){ return this; } }; Object.defineProperty(c, Symbol.species, { configurable: true, get: Object.defineProperty(Object.getOwnPropertyDescriptor(g, Symbol.species).get, 'name', { configurable: true, value: 'get [Symbol.species]' }) }); }
  each.call([Array, Map, Set, Promise, RegExp, ArrayBuffer, H.TypedArray.constructor], self);

  add(Array, {
    from(src, f, t){
      if (src === null || src === undefined) throw new TypeError(src + ' is not iterable');
      if (f !== undefined) fn(f);
      var C = H.isCtor(this) && this !== Array ? this : null, r, i = 0, get = src[Symbol.iterator];
      if (get !== undefined && get !== null) { r = C ? new C() : []; for (var v of { [Symbol.iterator]: function(){ return get.call(src); } }) { put(r, i, f ? f.call(t, v, i) : v); i++; } }
      else { src = Object(src); var n = len(src); r = C ? new C(n) : new Array(n); for (; i < n; i++) put(r, i, f ? f.call(t, src[i], i) : src[i]); }
      r.length = i;
      return r;
    },
    async fromAsync(src, f, t){ var r = [], i = 0; if (src[Symbol.asyncIterator] || src[Symbol.iterator]) for await (var v of src) r.push(f ? await f.call(t, v, i++) : v); else for (; i < len(src); i++) { v = await src[i]; r.push(f ? await f.call(t, v, i) : v); } return r; }
  });

  var typed = H.TypedArray;
  add(typed, shared);
  add(typed, {
    map(f, t){ fn(f); var r = new this.constructor(this.length); for (var i = 0; i < this.length; i++) r[i] = f.call(t, this[i], i, this); return r; },
    filter(f, t){ fn(f); var r = []; for (var i = 0; i < this.length; i++) if (f.call(t, this[i], i, this)) r.push(this[i]); return new this.constructor(r); },
    toReversed(){ return this.slice().reverse(); }, toSorted(f){ return this.slice().sort(f); }, with(i, v){ var r = this.slice(); r[i < 0 ? r.length + i : i] = v; return r; },
    indexOf(v, i){ return Array.prototype.indexOf.call(this, v, i); }, lastIndexOf(v){ return arguments.length > 1 ? Array.prototype.lastIndexOf.call(this, v, arguments[1]) : Array.prototype.lastIndexOf.call(this, v); },
    includes(v, i){ return Array.prototype.includes.call(this, v, i); }, join(s){ return Array.prototype.join.call(this, s); },
    reverse(){ for (var i = 0, j = this.length - 1; i < j; i++, j--) { var t = this[i]; this[i] = this[j]; this[j] = t; } return this; },
    toLocaleString(){ return Array.prototype.toLocaleString.call(this); }
  });
  Object.defineProperty(typed, 'toString', { configurable: true, writable: true, value: Array.prototype.toString });
  add(typed.constructor, { from(src, f, t){ return new this(Array.from(src, f, t)); }, of(){ return new this(Array.prototype.slice.call(arguments)); } });

  add(Object, {
    fromEntries(list){ var o = {}; for (var e of list) { if (e === null || typeof e !== 'object') throw new TypeError('Iterator value ' + e + ' is not an entry object'); put(o, e[0], e[1]); } return o; },
    groupBy(list, f){ var o = Object.create(null), i = 0; for (var v of list) { var k = f(v, i++); (o[k] || (o[k] = [])).push(v); } return o; }
  });
  add(Map, { groupBy(list, f){ var m = new Map(), i = 0; for (var v of list) { var k = f(v, i++); if (m.has(k)) m.get(k).push(v); else m.set(k, [v]); } return m; } });
  add(Map.prototype, { forEach(f, t){ fn(f); for (var e of this.entries()) f.call(t, e[1], e[0], this); }, getOrInsert(k, v){ if (this.has(k)) return this.get(k); this.set(k, v); return v; }, getOrInsertComputed(k, f){ if (this.has(k)) return this.get(k); var v = f(k); this.set(k, v); return v; } });
  add(Set.prototype, {
    forEach(f, t){ fn(f); for (var v of this.values()) f.call(t, v, v, this); },
    union(o){ var r = new Set(this); for (var v of { [Symbol.iterator]: () => o.keys() }) r.add(v); return r; },
    intersection(o){ var r = new Set(); for (var v of this) if (o.has(v)) r.add(v); return r; },
    difference(o){ var r = new Set(); for (var v of this) if (!o.has(v)) r.add(v); return r; },
    symmetricDifference(o){ var r = new Set(this); for (var v of { [Symbol.iterator]: () => o.keys() }) if (this.has(v)) r.delete(v); else r.add(v); return r; },
    isSubsetOf(o){ for (var v of this) if (!o.has(v)) return false; return true; },
    isSupersetOf(o){ for (var v of { [Symbol.iterator]: () => o.keys() }) if (!this.has(v)) return false; return true; },
    isDisjointFrom(o){ for (var v of this) if (o.has(v)) return false; return true; }
  });

  // --- Promesas ---
  function capability(C){ var c = {}; c.promise = new C(function(a, b){ c.resolve = a; c.reject = b; }); return c; }
  function gather(C, list, each){
    var c = capability(C);
    try {
      var left = 1, i = 0, out = [], res = fn(C.resolve);
      for (var v of list) { left++; each(res.call(C, v), i++, out, function(){ if (--left === 0) c.resolve(out); }, c); }
      if (--left === 0) c.resolve(out);
    } catch (e) { c.reject(e); }
    return c.promise;
  }
  add(Promise, {
    all(list){ return gather(this, list, function(p, i, out, done, c){ var used = false; p.then(function(v){ if (used) return; used = true; out[i] = v; done(); }, c.reject); }); },
    allSettled(list){ return gather(this, list, function(p, i, out, done){ p.then(function(v){ out[i] = { status: 'fulfilled', value: v }; done(); }, function(e){ out[i] = { status: 'rejected', reason: e }; done(); }); }); },
    race(list){ var c = capability(this); try { for (var v of list) this.resolve(v).then(c.resolve, c.reject); } catch (e) { c.reject(e); } return c.promise; },
    any(list){ var c = capability(this), bad = [], left = 1, i = 0; function none(){ if (--left === 0) c.reject(new AggregateError(bad, 'All promises were rejected')); } try { for (var v of list) { left++; (function(i, C){ C.resolve(v).then(c.resolve, function(e){ bad[i] = e; none(); }); })(i++, this); } none(); } catch (e) { c.reject(e); } return c.promise; },
    withResolvers(){ return capability(this); },
    try(f){ var a = Array.prototype.slice.call(arguments, 1); return new this(function(ok){ ok(f.apply(undefined, a)); }); }
  });
  add(Promise.prototype, {
    catch(f){ return this.then(undefined, f); },
    finally(f){ if (typeof f !== 'function') return this.then(f, f); var C = this.constructor && this.constructor.resolve ? this.constructor : Promise; return this.then(function(v){ return C.resolve(f()).then(function(){ return v; }); }, function(e){ return C.resolve(f()).then(function(){ throw e; }); }); }
  });

  // --- Recorridos ---
  var It = H.Iterator;
  function Iterator(){ if (new.target === undefined || new.target === Iterator) throw new TypeError('Abstract class Iterator not directly constructable'); }
  Object.defineProperty(Iterator, 'prototype', { value: It });
  Object.defineProperty(It, 'constructor', { configurable: true, writable: true, value: Iterator });
  Object.defineProperty(It, Symbol.toStringTag, { configurable: true, writable: true, value: 'Iterator' });
  Object.defineProperty(globalThis, 'Iterator', { configurable: true, writable: true, value: Iterator });
  function from(it){ return { [Symbol.iterator]: function(){ return it; } }; }
  add(It, {
    *map(f){ fn(f); var i = 0; for (var v of from(this)) yield f(v, i++); },
    *filter(f){ fn(f); var i = 0; for (var v of from(this)) if (f(v, i++)) yield v; },
    *take(n){ if (n <= 0) return; for (var v of from(this)) { yield v; if (--n <= 0) return; } },
    *drop(n){ for (var v of from(this)) if (n > 0) n--; else yield v; },
    *flatMap(f){ fn(f); var i = 0; for (var v of from(this)) yield* f(v, i++); },
    reduce(f, a){ fn(f); var first = arguments.length < 2, i = 0; for (var v of from(this)) { if (first) { a = v; first = false; } else a = f(a, v, i); i++; } if (first) throw new TypeError('Reduce of a done iterator with no initial value'); return a; },
    toArray(){ var r = []; for (var v of from(this)) r.push(v); return r; },
    forEach(f){ fn(f); var i = 0; for (var v of from(this)) f(v, i++); },
    some(f){ var i = 0; for (var v of from(this)) if (f(v, i++)) return true; return false; },
    every(f){ var i = 0; for (var v of from(this)) if (!f(v, i++)) return false; return true; },
    find(f){ var i = 0; for (var v of from(this)) if (f(v, i++)) return v; }
  });
  add(Iterator, { from(o){ var it = o[Symbol.iterator] ? o[Symbol.iterator]() : o; return it instanceof Iterator ? it : Object.setPrototypeOf({ next: function(){ return it.next(); }, return: function(){ return it.return ? it.return() : { value: undefined, done: true }; } }, It); } });
  H.asyncFromSync = function(it){
    function pass(m){ return function(v){ try { var r = m === 'next' ? it.next(v) : it[m] ? it[m](v) : m === 'return' ? { value: v, done: true } : (function(){ throw v; })(); return Promise.resolve(r.value).then(function(x){ return { value: x, done: !!r.done }; }); } catch (e) { return Promise.reject(e); } }; }
    return { next: pass('next'), return: pass('return'), throw: pass('throw') };
  };

  // --- Textos y expresiones regulares ---
  add(String, { raw(s){ var r = s.raw, n = len(r), out = ''; for (var i = 0; i < n; i++) { out += r[i]; if (i + 1 < n && i + 1 < arguments.length) out += arguments[i + 1]; } return out; } });
  Object.defineProperty(RegExp.prototype, Symbol.matchAll, { configurable: true, writable: true, value: { [Symbol.matchAll](s){
    s = String(s); var r = new RegExp(this, this.flags), all = r.global, u = r.unicode; r.lastIndex = this.lastIndex;
    return (function*(){ for (;;) { var m = r.exec(s); if (m === null) return; yield m; if (!all) return; if (m[0] === '') r.lastIndex += u && s.codePointAt(r.lastIndex) > 0xffff ? 2 : 1; } })();
  } }[Symbol.matchAll] });
  each.call([['anchor', 'a', 'name'], ['big', 'big'], ['bold', 'b'], ['fixed', 'tt'], ['fontcolor', 'font', 'color'], ['fontsize', 'font', 'size'], ['italics', 'i'], ['link', 'a', 'href'], ['small', 'small'], ['strike', 'strike'], ['sub', 'sub'], ['sup', 'sup']], function(x){
    var o = {}; o[x[0]] = function(v){ return '<' + x[1] + (x[2] ? ' ' + x[2] + '="' + String(v).replace(/"/g, '&quot;') + '"' : '') + '>' + this + '</' + x[1] + '>'; }; Object.defineProperty(o[x[0]], 'name', { configurable: true, value: x[0] }); if (!x[2]) Object.defineProperty(o[x[0]], 'length', { configurable: true, value: 0 }); add(String.prototype, o); });
  add(String.prototype, { trimLeft: String.prototype.trimStart, trimRight: String.prototype.trimEnd });
  add(RegExp, { escape(s){ return String(s).replace(/[\\^$.*+?()[\]{}|\/]/g, '\\$&').replace(/^[0-9a-zA-Z]/, function(c){ return '\\x' + c.charCodeAt(0).toString(16); }); } });

  function FinalizationRegistry(){ if (!new.target) throw new TypeError("Constructor FinalizationRegistry requires 'new'"); }
  add(FinalizationRegistry.prototype, { register(){}, unregister(){ return false; } });
  Object.defineProperty(globalThis, 'FinalizationRegistry', { configurable: true, writable: true, value: FinalizationRegistry });

  // --- Idiomas: español e inglés, lo justo para fechas, números y plurales ---
  var MES = ['enero', 'febrero', 'marzo', 'abril', 'mayo', 'junio', 'julio', 'agosto', 'septiembre', 'octubre', 'noviembre', 'diciembre'], MON = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
  var DIA = ['domingo', 'lunes', 'martes', 'miércoles', 'jueves', 'viernes', 'sábado'], DAY = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
  // Unidades: las que se escriben igual en los dos idiomas, y las que no.
  var CORTA = { meter: 'm', kilometer: 'km', centimeter: 'cm', millimeter: 'mm', mile: 'mi', gram: 'g', kilogram: 'kg', bit: 'bit', kilobit: 'kb', megabit: 'Mb', gigabit: 'Gb', byte: 'byte', kilobyte: 'kB', megabyte: 'MB', gigabyte: 'GB', terabyte: 'TB', millisecond: 'ms', hectare: 'ha' };
  var SHORT = { liter: 'L', milliliter: 'mL', second: 'sec', minute: 'min', hour: 'hr', day: 'day', week: 'wk', month: 'mth', year: 'yr', foot: 'ft', inch: 'in', yard: 'yd', pound: 'lb', ounce: 'oz', degree: 'deg' };
  var CORTO = { liter: 'l', milliliter: 'ml', second: 's', minute: 'min', hour: 'h', day: 'd', week: 'sem.', month: 'm.', year: 'a.', foot: 'ft', inch: 'in', yard: 'yd', pound: 'lb', ounce: 'oz', degree: '°' };
  var LARGA = { meter: 'metro', kilometer: 'kilómetro', centimeter: 'centímetro', millimeter: 'milímetro', mile: 'milla', gram: 'gramo', kilogram: 'kilogramo', liter: 'litro', second: 'segundo', minute: 'minuto', hour: 'hora', day: 'día', week: 'semana', year: 'año', foot: 'pie', inch: 'pulgada', degree: 'grado' };
  function pick(l){ if (Array.isArray(l)) l = l[0]; return l === undefined ? 'es-ES' : String(l); }
  function two(n){ return n < 10 ? '0' + n : String(n); }
  function group(s, sep, min){ if (s.length < min) return s; var out = ''; while (s.length > 3) { out = sep + s.slice(-3) + out; s = s.slice(0, -3); } return s + out; }
  function number(v, l, o){
    o = o || {}; var es = !/^en|^ja|^zh|^ko|^th/.test(l);
    if (typeof v === 'bigint') return group(String(v), es ? '.' : ',', es ? 5 : 4);
    v = Number(v); if (v !== v) return 'NaN'; if (!isFinite(v)) return v < 0 ? '-∞' : '∞';
    var money = o.style === 'currency', pct = o.style === 'percent'; if (pct) v *= 100;
    var tail = '';
    if (o.notation === 'compact') { var a = Math.abs(v), st = es ? [[1e12, ' B'], [1e6, ' M'], [1e3, ' mil']] : [[1e12, 'T'], [1e9, 'B'], [1e6, 'M'], [1e3, 'K']]; for (var i = 0; i < st.length; i++) if (a >= st[i][0]) { v /= st[i][0]; tail = st[i][1]; break; } if (o.maximumFractionDigits === undefined) o = Object.assign({}, o, { maximumFractionDigits: Math.abs(v) < 100 && tail ? 1 : 0, minimumFractionDigits: 0 }); }
    var lo = o.minimumFractionDigits, hi = o.maximumFractionDigits;
    if (lo === undefined) lo = money ? 2 : 0; if (hi === undefined) hi = Math.max(lo, money ? 2 : pct ? 0 : 3); if (lo > hi) lo = hi;
    var s = o.maximumSignificantDigits ? String(Number(Math.abs(v).toPrecision(o.maximumSignificantDigits))) : Math.abs(v).toFixed(hi), p = s.split('.'), f = p[1] || '';
    while (f.length > lo && f[f.length - 1] === '0') f = f.slice(0, -1);
    var n = p[0]; while (n.length < (o.minimumIntegerDigits || 1)) n = '0' + n;
    if (o.useGrouping !== false) n = group(n, es ? '.' : ',', es ? 5 : 4);
    var out = n + (f ? (es ? ',' : '.') + f : '') + tail;
    if (money) { var sym = { EUR: '€', USD: es ? 'US$' : '$', GBP: '£', JPY: '¥' }[o.currency] || o.currency; out = es ? out + ' ' + sym : sym + out; }
    if (pct) out += es ? ' %' : '%'; if (o.style === 'unit') { var long = o.unitDisplay === 'long', u = String(o.unit), many = Math.abs(v) !== 1, tie = o.unitDisplay === 'narrow' && !es ? '' : ' ';
      out += (u === 'percent' ? '%' : u === 'celsius' && !long ? (es ? ' ' : '') + '°C' : u === 'fahrenheit' && !long ? (es ? ' ' : '') + '°F' : tie + u.split('-per-').map(function(k, i){ return long ? (es ? LARGA[k] || k : k) + (many && !i ? 's' : '') : CORTA[k] ? CORTA[k] : es ? CORTO[k] || k : (SHORT[k] || k) + (many && !i && /^(day|week|month|year)$/.test(k) && tie ? 's' : ''); }).join(long ? es ? ' por ' : ' per ' : '/')); }
    return (v < 0 && /[1-9]/.test(out) ? '-' : o.signDisplay === 'always' ? '+' : '') + out;
  }
  function date(d, l, o, want){
    d = d === undefined ? new Date() : new Date(d); if (isNaN(d)) { if (want === 'intl') throw new RangeError('Invalid time value'); return 'Invalid Date'; }
    o = Object.assign({}, o); var es = !/^en/.test(l), utc = /^(utc|gmt)$/i.test(o.timeZone || '');
    if (o.dateStyle || o.timeStyle) { var ds = o.dateStyle, ts = o.timeStyle; if (ds) { o.day = 'numeric'; o.month = ds === 'short' ? 'numeric' : ds === 'medium' ? 'short' : 'long'; o.year = 'numeric'; if (ds === 'full') o.weekday = 'long'; } if (ts) { o.hour = 'numeric'; o.minute = '2-digit'; if (ts !== 'short') o.second = '2-digit'; } }
    var hasD = o.weekday || o.year || o.month || o.day, hasT = o.hour || o.minute || o.second;
    if (!hasD && want !== 'time' && !(hasT && want !== 'date')) o.year = o.month = o.day = 'numeric';
    if (!hasT && (want === 'time' || want === 'all' && !hasD)) { o.hour = 'numeric'; o.minute = o.second = '2-digit'; }
    var g = function(n){ return d['get' + (utc ? 'UTC' : '') + n](); }, out = [];
    var Y = o.year === '2-digit' ? two(g('FullYear') % 100) : g('FullYear'), D = o.day === '2-digit' ? two(g('Date')) : g('Date'), M = g('Month'), cut = function(s){ return s.slice(0, 3); };
    var words = o.month === 'long' || o.month === 'short', mt = words ? (es ? MES : MON)[M] : o.month === '2-digit' ? two(M + 1) : M + 1; if (o.month === 'short') mt = cut(mt);
    var W = o.weekday ? (es ? DIA : DAY)[g('Day')] : ''; if (o.weekday === 'short') W = cut(W);
    if (es) { var x = words ? [o.day && D, o.month && mt, o.year && Y].filter(Boolean).join(o.month === 'long' ? ' de ' : ' ') : [o.day && D, o.month && mt, o.year && Y].filter(Boolean).join('/'); if (W || x) out.push([W, x].filter(Boolean).join(', ')); }
    else { x = words ? [[o.month && mt, o.day && D].filter(Boolean).join(' '), o.year && Y].filter(Boolean).join(o.day ? ', ' : ' ') : [o.month && mt, o.day && D, o.year && Y].filter(Boolean).join('/'); if (W || x) out.push([W, x].filter(Boolean).join(', ')); }
    if (o.hour || o.minute || o.second) { var h = g('Hours'), h12 = o.hour12 !== undefined ? o.hour12 : o.hourCycle ? /h1[12]/.test(o.hourCycle) : !es, hh = h12 ? h % 12 || 12 : h; out.push([o.hour && (o.hour === '2-digit' ? two(hh) : hh), o.minute && two(g('Minutes')), o.second && two(g('Seconds'))].filter(function(v){ return v !== undefined && v !== ''; }).join(':') + (h12 && o.hour ? h < 12 ? ' AM' : ' PM' : '')); }
    return out.join(', ');
  }
  var Intl = {};
  function kind(name, make){
    var C = function(l, o){ if (!(this instanceof C)) return new C(l, o); Object.defineProperty(this, '_', { value: { l: pick(l), o: Object.assign({}, o) } }); };
    Object.defineProperty(C, 'name', { value: name });
    C.supportedLocalesOf = function(l){ return Array.isArray(l) ? l.slice() : l === undefined ? [] : [l]; };
    add(C.prototype, make); Object.defineProperty(C.prototype, Symbol.toStringTag, { configurable: true, value: 'Intl.' + name });
    Object.defineProperty(Intl, name, { configurable: true, writable: true, value: C });
  }
  function base(t, more){ return Object.assign({ locale: t._.l, numberingSystem: 'latn' }, more, t._.o); }
  kind('NumberFormat', { get format(){ var t = this; return function(v){ return number(v, t._.l, t._.o); }; }, formatToParts(v){ return [{ type: 'literal', value: this.format(v) }]; }, resolvedOptions(){ return base(this, { style: 'decimal', minimumFractionDigits: 0, maximumFractionDigits: 3 }); } });
  kind('DateTimeFormat', { get format(){ var t = this; return function(d){ return date(d, t._.l, t._.o, 'intl'); }; }, formatToParts(d){ var m = this.format(d).match(/\d+|\D+/g) || [], k = ['day', 'month', 'year', 'hour', 'minute', 'second'], i = 0; return m.map(function(v){ return { type: /\d/.test(v) ? k[i++] || 'literal' : 'literal', value: v }; }); }, formatRange(a, b){ return this.format(a) + ' – ' + this.format(b); }, resolvedOptions(){ return base(this, { calendar: 'gregory', timeZone: H.zoneName }); } });
  kind('Collator', { get compare(){ var o = this._.o; return function(a, b){ if (o.numeric && !isNaN(a) && !isNaN(b)) return Math.sign(a - b); if (o.sensitivity === 'base' || o.sensitivity === 'accent') { a = String(a).toLowerCase(); b = String(b).toLowerCase(); } return String(a).localeCompare(String(b)); }; }, resolvedOptions(){ return base(this, { usage: 'sort', sensitivity: 'variant' }); } });
  kind('PluralRules', { select(n){ if (this._.o.type === 'ordinal') { if (!/^en/.test(this._.l)) return 'other'; var d = n % 10, c = n % 100; return d === 1 && c !== 11 ? 'one' : d === 2 && c !== 12 ? 'two' : d === 3 && c !== 13 ? 'few' : 'other'; } return Number(n) === 1 ? 'one' : 'other'; }, resolvedOptions(){ return base(this, { type: 'cardinal', pluralCategories: ['one', 'other'] }); } });
  kind('RelativeTimeFormat', { format(v, u){ var es = !/^en/.test(this._.l), n = Math.abs(v); u = String(u).replace(/s$/, ''); if (this._.o.numeric === 'auto' && u === 'day' && n < 2) return (es ? ['ayer', 'hoy', 'mañana'] : ['yesterday', 'today', 'tomorrow'])[v + 1]; var w = es ? { second: 'segundo', minute: 'minuto', hour: 'hora', day: 'día', week: 'semana', month: 'mes', quarter: 'trimestre', year: 'año' }[u] : u; w += n === 1 ? '' : es && w === 'mes' ? 'es' : 's'; var t = number(n, this._.l) + ' ' + w, back = v < 0 || Object.is(v, -0); return es ? (back ? 'hace ' : 'dentro de ') + t : back ? t + ' ago' : 'in ' + t; }, resolvedOptions(){ return base(this, { numeric: 'always' }); } });
  kind('ListFormat', { format(l){ l = Array.from(l); var es = !/^en/.test(this._.l), w = this._.o.type === 'disjunction' ? es ? 'o' : 'or' : es ? 'y' : 'and'; if (l.length < 2) return l.join(''); return l.slice(0, -1).join(', ') + (!es && l.length > 2 ? ',' : '') + ' ' + w + ' ' + l[l.length - 1]; } });
  kind('DisplayNames', { of(c){ return c; } });
  kind('Segmenter', { segment(s){ var g = this._.o.granularity; s = String(s); var i = 0, l = (g === 'word' ? s.match(/[\p{L}\p{N}_]+|[^\p{L}\p{N}_]/gu) || [] : Array.from(s)).map(function(x){ var r = { segment: x, index: i, input: s }; if (g === 'word') r.isWordLike = /[\p{L}\p{N}]/u.test(x); i += x.length; return r; }); return { [Symbol.iterator](){ return l[Symbol.iterator](); }, containing(n){ return l.find(function(x){ return n >= x.index && n < x.index + x.segment.length; }); } }; } });
  kind('Locale', { get baseName(){ return this._.l; }, get language(){ return this._.l.split('-')[0]; }, get region(){ return (/-([A-Z]{2})/.exec(this._.l) || [])[1]; }, toString(){ return this._.l; }, maximize(){ return this; }, minimize(){ return this; } });
  Intl.getCanonicalLocales = function(l){ return l === undefined ? [] : Array.isArray(l) ? l.slice() : [String(l)]; };
  Intl.supportedValuesOf = function(){ return []; };
  Object.defineProperty(Intl, Symbol.toStringTag, { configurable: true, value: 'Intl' });
  Object.defineProperty(globalThis, 'Intl', { configurable: true, writable: true, value: Intl });
  add(Number.prototype, { toLocaleString(l, o){ return number(Number(this), pick(l), o); } });
  add(Date.prototype, { toLocaleDateString(l, o){ return date(this, pick(l), o, 'date'); }, toLocaleTimeString(l, o){ return date(this, pick(l), o, 'time'); }, toLocaleString(l, o){ return date(this, pick(l), o, 'all'); } });

  // Cuántos parámetros dice tener cada una: los opcionales no cuentan.
  each.call([[Array.prototype, 'every filter find findIndex findLast findLastIndex flatMap forEach map reduce reduceRight some', 1], [Array.prototype, 'copyWithin toSpliced', 2], [H.TypedArray, 'every filter find findIndex findLast findLastIndex forEach map reduce reduceRight some', 1], [H.TypedArray, 'copyWithin', 2], [Array, 'from fromAsync', 1], [Map.prototype, 'forEach', 1], [Set.prototype, 'forEach', 1], [Date.prototype, 'toLocaleString toLocaleDateString toLocaleTimeString', 0], [Number.prototype, 'toLocaleString', 0]], function(x){
    each.call(x[1].split(' '), function(n){ var f = Object.prototype.hasOwnProperty.call(x[0], n) && x[0][n]; if (f) Object.defineProperty(f, 'length', { configurable: true, value: x[2] }); }); });

  add(Error, { isError(v){ return H.class(v) === 'Error'; } });
  add(Math, { f16round(x){
    x = +x; var a = Math.abs(x); if (!(a > 0) || a === Infinity) return x; if (a >= 65520) return x < 0 ? -Infinity : Infinity;
    // El paso entre dos números de 16 bits de ese tamaño; a medias, al par.
    var step = 2 ** -24; while (a >= step * 2048) step *= 2;
    var n = a / step, f = Math.floor(n), d = n - f; if (d > .5 || d === .5 && f % 2) f++;
    return x < 0 ? -f * step : f * step;
  } });

  // --- Uint8Array en base64 y en hexadecimal ---
  var ABC = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/', HEX = '0123456789abcdef';
  function octets(v){ if (H.class(v) !== 'Uint8Array') throw new TypeError('this is not a Uint8Array'); return v; }
  function option(o, k, l){ if (o === undefined) return l[0]; if (o === null || typeof o !== 'object' && typeof o !== 'function') throw new TypeError('options is not an object'); var v = o[k]; if (v === undefined) return l[0]; if (typeof v !== 'string' || !l.includes(v)) throw new TypeError(k + ' is not valid'); return v; }
  function plainText(s){ if (typeof s !== 'string') throw new TypeError('expected a string'); return s; }
  // Lee lo que quepa. Devuelve lo leído, los octetos y si algo estaba mal.
  function decode64(s, url, last, room){
    var out = [], used = 0, i = 0, q = [], bad = false;
    function put(n){ var v = 0; for (var j = 0; j < 4; j++) v = v * 64 + (q[j] || 0); for (j = 0; j < n; j++) out.push(v >> 16 - 8 * j & 255); q = []; }
    function skip(){ while (i < s.length && ' \t\n\f\r'.includes(s[i])) i++; }
    if (room === 0) return [0, out, false];
    for (;;) {
      skip();
      if (i === s.length) {
        if (q.length) { if (last === 'stop-before-partial') break; if (last === 'strict' || q.length === 1) { bad = true; break; } put(q.length - 1); }
        used = s.length; break;
      }
      var c = s[i++];
      if (c === '=') {
        if (q.length < 2) { bad = true; break; }
        skip();
        if (q.length === 2) { if (i === s.length) { bad = last !== 'stop-before-partial'; break; } if (s[i] === '=') { i++; skip(); } else { bad = true; break; } }
        if (i < s.length) { bad = true; break; }
        if (last === 'strict' && (q.length === 2 ? q[1] & 15 : q[2] & 3)) { bad = true; break; }
        put(q.length - 1); used = s.length; break;
      }
      if (url) { if (c === '+' || c === '/') { bad = true; break; } if (c === '-') c = '+'; else if (c === '_') c = '/'; }
      var n = ABC.indexOf(c); if (n < 0) { bad = true; break; }
      if (room - out.length === 1 && q.length === 2 || room - out.length === 2 && q.length === 3) break;
      q.push(n); if (q.length === 4) { put(3); used = i; if (out.length === room) break; }
    }
    return [used, out, bad];
  }
  function decode16(s, room){ var out = [], i = 0; if (s.length % 2) return [0, out, true]; for (; i < s.length && out.length < room; i += 2) { var a = HEX.indexOf(s[i].toLowerCase()), b = HEX.indexOf(s[i + 1].toLowerCase()); if (a < 0 || b < 0) return [i, out, true]; out.push(a * 16 + b); } return [i, out, false]; }
  function done(r, what){ if (r[2]) throw new SyntaxError('The string is not valid ' + what); return r; }
  function fill(to, r, what){ to.set(r[1]); done(r, what); return { read: r[0], written: r[1].length }; }
  var CHUNK = ['loose', 'strict', 'stop-before-partial'], KIND = ['base64', 'base64url'];
  add(Uint8Array, {
    fromBase64(s){ plainText(s); var o = arguments[1], url = option(o, 'alphabet', KIND) !== 'base64', l = option(o, 'lastChunkHandling', CHUNK); return new Uint8Array(done(decode64(s, url, l, Infinity), 'base64')[1]); },
    fromHex(s){ return new Uint8Array(done(decode16(plainText(s), Infinity), 'hex')[1]); }
  });
  add(Uint8Array.prototype, {
    setFromBase64(s){ octets(this); plainText(s); var o = arguments[1], url = option(o, 'alphabet', KIND) !== 'base64', l = option(o, 'lastChunkHandling', CHUNK); return fill(this, decode64(s, url, l, this.length), 'base64'); },
    setFromHex(s){ octets(this); return fill(this, decode16(plainText(s), this.length), 'hex'); },
    toBase64(){ octets(this); var o = arguments[0], url = option(o, 'alphabet', KIND) !== 'base64', bare = o !== undefined && !!o.omitPadding, r = ''; for (var i = 0; i < this.length; i += 3) { var n = this.length - i, v = this[i] << 16 | (n > 1 ? this[i + 1] << 8 : 0) | (n > 2 ? this[i + 2] : 0); r += ABC[v >> 18] + ABC[v >> 12 & 63] + (n > 1 ? ABC[v >> 6 & 63] : bare ? '' : '=') + (n > 2 ? ABC[v & 63] : bare ? '' : '='); } return url ? r.replace(/\+/g, '-').replace(/\//g, '_') : r; },
    toHex(){ octets(this); var r = ''; for (var i = 0; i < this.length; i++) r += HEX[this[i] >> 4] + HEX[this[i] & 15]; return r; }
  });
})
