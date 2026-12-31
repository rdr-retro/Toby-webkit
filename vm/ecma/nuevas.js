// Piezas que solo usan algunas páginas: se cargan al nombrarlas. Transiciones y
// animaciones, compresión, permisos y cookies con promesas.
(function(H, F, G, hide, fire, DOMException, EventTarget, Event, Element, document, setTimeout, clearTimeout, TransformStream, bytesOf){
'use strict';
var secret = Symbol('interno');
function guard(k){ if (k !== secret) throw new TypeError('Illegal constructor'); }
function named(C){ Object.defineProperty(C.prototype, Symbol.toStringTag, { configurable: true, value: C.name }); return C; }
function handlers(C, l){ l.forEach(function(n){ var K = Symbol(n); Object.defineProperty(C.prototype, 'on' + n, { configurable: true, enumerable: true, get: function(){ return this[K] || null; }, set: function(f){ if (this[K]) this.removeEventListener(n, this[K]); this[K] = typeof f === 'function' ? f : null; if (this[K]) this.addEventListener(n, this[K]); } }); }); }

// --- Transiciones y animaciones de las hojas de estilo ----------------------
// Toby enseña directamente el final, pero cuenta el tiempo y avisa como manda el
// estándar: hay páginas que no siguen hasta que se lo dicen.
var FADES = ['opacity', 'transform', 'visibility', 'width', 'height', 'max-width', 'max-height', 'min-width', 'min-height', 'top', 'right', 'bottom', 'left', 'color', 'background-color', 'margin-top', 'margin-right', 'margin-bottom', 'margin-left', 'padding-top', 'padding-right', 'padding-bottom', 'padding-left', 'border-top-color', 'border-bottom-color', 'box-shadow', 'font-size', 'z-index', 'flex-grow'];
var WIDE = { margin: 1, padding: 1, 'border-color': 1, inset: 1 }, MOST = 200;
function css(e, k){ return H.computed(e, k, 0) || ''; }
function pieces(s){ var out = [], d = 0, a = ''; for (var i = 0; i < s.length; i++) { var c = s[i]; if (c === '(') d++; else if (c === ')') d--; if (c === ',' && !d) { out.push(a.trim()); a = ''; } else a += c; } if (a.trim()) out.push(a.trim()); return out; }
function ms(t){ var n = parseFloat(t); return n !== n ? 0 : /ms$/i.test(t) ? n : n * 1000; }
function words(s){ return s.match(/[^\s(]+(\([^)]*\))?/g) || []; }
var TIME = /^[-+]?[\d.]+m?s$/i;
// Qué propiedades cambian poco a poco, cuánto tardan y cuánto esperan.
function fades(e){
  var l = pieces(css(e, 'transition') || css(e, '-webkit-transition')).map(function(p){ var w = words(p), t = w.filter(function(x){ return TIME.test(x); }); return { p: w.find(function(x){ return !TIME.test(x) && !/^(ease|linear|step|cubic|allow-|normal$)/i.test(x); }) || 'all', d: ms(t[0] || '0'), w: ms(t[1] || '0') }; });
  var p = pieces(css(e, 'transition-property')), d = pieces(css(e, 'transition-duration')), w = pieces(css(e, 'transition-delay'));
  if (p.length) l = p.map(function(n, i){ return { p: n, d: l[i % l.length] ? l[i % l.length].d : 0, w: l[i % l.length] ? l[i % l.length].w : 0 }; });
  if (!l.length && d.length) l = [{ p: 'all', d: 0, w: 0 }];
  if (d.length) l.forEach(function(x, i){ x.d = ms(d[i % d.length]); });
  if (w.length) l.forEach(function(x, i){ x.w = ms(w[i % w.length]); });
  return l.filter(function(x){ return x.p !== 'none' && x.d + x.w > 0; });
}
function plays(e){
  var l = pieces(css(e, 'animation') || css(e, '-webkit-animation')).map(function(p){ var w = words(p), t = w.filter(function(x){ return TIME.test(x); }), n = w.find(function(x){ return /^(infinite|[\d.]+)$/i.test(x); }); return { n: w.find(function(x){ return !TIME.test(x) && !/^(infinite|[\d.]+|none|forwards|both|backwards|normal|reverse|alternate|alternate-reverse|running|paused|ease|linear|ease-in|ease-out|ease-in-out|step-start|step-end)$/i.test(x) && !/^(steps|cubic-bezier|linear)\(/i.test(x); }), d: ms(t[0] || '0'), w: ms(t[1] || '0'), c: n ? n.toLowerCase() === 'infinite' ? Infinity : +n : 1 }; });
  var n = pieces(css(e, 'animation-name')), d = pieces(css(e, 'animation-duration')), c = pieces(css(e, 'animation-iteration-count'));
  if (n.length) l = n.map(function(x, i){ return Object.assign({ d: 0, w: 0, c: 1 }, l[i], { n: x }); });
  if (d.length) l.forEach(function(x, i){ x.d = ms(d[i % d.length]); });
  if (c.length) l.forEach(function(x, i){ x.c = c[i % c.length] === 'infinite' ? Infinity : +c[i % c.length] || 1; });
  return l.filter(function(x){ return x.n && x.n !== 'none'; });
}
var roots = [], known = new Map(), going = new Map(), planned = 0, eye = null;
function look(e){ var v = {}; FADES.forEach(function(k){ v[k] = css(e, k); }); return { v: v, a: plays(e) }; }
// En una página grande solo se mira lo que se toca: hay bibliotecas que escuchan
// todo desde arriba, y repasarla entera en cada cambio la frenaría.
var touched = new Set(), cost = 0;
function all(r){ var q = r.querySelectorAll('*'); return q.length < MOST ? [r].concat(Array.from(q)) : [r]; }
function touch(l){ l.forEach(function(m){ [m.target].concat(Array.from(m.addedNodes || []).slice(0, 8)).forEach(function(e){ if (e instanceof Element && touched.size < 60) touched.add(e); }); }); }
function tell(e, C, t, o){ fire(e, new C(t, Object.assign({ bubbles: true, cancelable: false }, o))); }
function covers(f, k){ return f === 'all' || f === k || f.replace(/^-webkit-/, '') === k || WIDE[f] && (k.indexOf(f + '-') === 0 || f === 'border-color' && /^border-.*color$/.test(k) || f === 'inset' && /^(top|right|bottom|left)$/.test(k)); }
function begin(e, k, f){
  var my = going.get(e); if (!my) going.set(e, my = {});
  if (my[k]) { clearTimeout(my[k].t); tell(e, G.TransitionEvent, 'transitioncancel', { propertyName: k, elapsedTime: (H.now() - my[k].at) / 1000 }); }
  var me = my[k] = { at: H.now(), t: 0 };
  tell(e, G.TransitionEvent, 'transitionrun', { propertyName: k, elapsedTime: 0 });
  me.t = setTimeout(function(){
    tell(e, G.TransitionEvent, 'transitionstart', { propertyName: k, elapsedTime: 0 });
    me.t = setTimeout(function(){ if (my[k] !== me) return; delete my[k]; var gone = !e.isConnected || css(e, 'display') === 'none'; tell(e, G.TransitionEvent, gone ? 'transitioncancel' : 'transitionend', { propertyName: k, elapsedTime: f.d / 1000 }); }, f.d);
  }, Math.max(0, f.w));
}
function play(e, a){ var o = { animationName: a.n, elapsedTime: 0 }; setTimeout(function(){ if (!e.isConnected) return; tell(e, G.AnimationEvent, 'animationstart', o); if (a.c !== Infinity) setTimeout(function(){ if (e.isConnected) tell(e, G.AnimationEvent, 'animationend', { animationName: a.n, elapsedTime: a.d * a.c / 1000 }); }, a.d * a.c); }, Math.max(0, a.w)); }
function check(first){
  planned = 0;
  roots = roots.filter(function(r){ return r.isConnected; });
  var seen = new Set();
  var from = H.now();
  roots.forEach(function(r){ all(r).forEach(function(e){ seen.add(e); }); });
  touched.forEach(function(e){ if (e.isConnected && roots.some(function(r){ return r.contains(e); })) seen.add(e); else touched.delete(e); });
  known.forEach(function(_, e){ if (!seen.has(e)) known.delete(e); });
  seen.forEach(function(e){
    var was = known.get(e), now = look(e); known.set(e, now);
    if (was) { var moved = FADES.filter(function(k){ return was.v[k] !== now.v[k]; }); if (moved.length) { var f = fades(e); moved.forEach(function(k){ var x = f.filter(function(x){ return covers(x.p, k); }).pop(); if (x) begin(e, k, x); }); } }
    if (was || !first) now.a.forEach(function(a){ if (!was || !was.a.some(function(b){ return b.n === a.n; })) play(e, a); });
  });
  cost = H.now() - from;
}
function watch(t){
  var r = t === G || t === document ? document.documentElement : t;
  if (!(r instanceof Element) || roots.includes(r) || roots.length > 40) return;
  if (!r.isConnected) { setTimeout(function(){ if (r.isConnected) watch(r); }, 0); return; }
  if (!eye) { eye = new G.MutationObserver(function(l){ touch(l); if (!planned) planned = setTimeout(check, Math.min(cost * 8, 400)); }); eye.observe(document, { subtree: true, childList: true, attributes: true }); }
  roots.push(r); check(true);
}

// --- `Element.animate` ------------------------------------------------------
var alive = new Set();
class AnimationEffect { constructor(k){ guard(k); } getTiming(){ return Object.assign({}, this[F].t); } getComputedTiming(){ var t = this[F].t, a = +t.duration * t.iterations; return Object.assign({}, t, { activeDuration: a, endTime: t.delay + a + t.endDelay }); } updateTiming(o){ Object.assign(this[F].t, o); } }
class KeyframeEffect extends AnimationEffect {
  constructor(e, k, o){ super(secret); o = typeof o === 'number' ? { duration: o } : o || {}; hide(this, F, { t: Object.assign({ delay: 0, endDelay: 0, fill: 'auto', iterationStart: 0, iterations: 1, duration: 0, direction: 'normal', easing: 'linear' }, o), e: e || null, k: frames(k) }); if (isNaN(+this[F].t.duration)) this[F].t.duration = 0; }
  get target(){ return this[F].e; } getKeyframes(){ return this[F].k.map(function(k){ return Object.assign({}, k); }); } setKeyframes(k){ this[F].k = frames(k); }
}
// De las dos formas de escribirlos: una lista de momentos, o listas por propiedad.
function frames(k){ if (!k) return []; if (typeof k[Symbol.iterator] === 'function') return Array.from(k, function(x, i){ return Object.assign({ offset: null, easing: 'linear' }, x); }); var n = 0; Object.keys(k).forEach(function(p){ n = Math.max(n, [].concat(k[p]).length); }); return Array.from({ length: n }, function(_, i){ var o = { offset: null, easing: 'linear' }; Object.keys(k).forEach(function(p){ var l = [].concat(k[p]); if (i < l.length) o[p] = l[i]; }); return o; }); }
class Animation extends EventTarget {
  constructor(effect, line){ super(); hide(this, F, { e: effect || null, at: null, held: 0, rate: 1, state: 'idle', t: 0 }); this.id = ''; this.timeline = line || null; this[F].ready = Promise.resolve(this); renew(this); }
  get effect(){ return this[F].e; } get playState(){ return this[F].state; } get pending(){ return false; } get ready(){ return this[F].ready; } get finished(){ return this[F].done; } get playbackRate(){ return this[F].rate; } set playbackRate(v){ this.updatePlaybackRate(v); } get startTime(){ return this[F].at; } get replaceState(){ return 'active'; }
  get currentTime(){ var d = this[F]; return d.state === 'idle' ? null : d.state === 'running' ? d.held + (H.now() - d.at) * d.rate : d.held; } set currentTime(v){ this[F].held = +v || 0; if (this[F].state === 'running') { this[F].at = H.now(); plan(this); } }
  play(){ var d = this[F]; if (d.state === 'running') return; if (d.state === 'finished' || d.state === 'idle') { d.held = d.rate < 0 ? lasts(this) : 0; if (d.state === 'finished') renew(this); } d.state = 'running'; d.at = H.now(); alive.add(this); plan(this); }
  pause(){ var d = this[F]; if (d.state !== 'running') return; d.held = this.currentTime; d.state = 'paused'; clearTimeout(d.t); }
  finish(){ var d = this[F], n = lasts(this); if (n === Infinity && d.rate > 0) throw new DOMException("Failed to execute 'finish' on 'Animation': Cannot finish Animation with an infinite target effect end.", 'InvalidStateError'); clearTimeout(d.t); d.held = d.rate < 0 ? 0 : n; end(this); }
  cancel(){ var d = this[F]; if (d.state === 'idle') return; clearTimeout(d.t); var was = d.state; d.state = 'idle'; d.held = 0; alive.delete(this); undo(this); if (was !== 'finished') { d.no(new DOMException('The user aborted a request.', 'AbortError')); d.done.catch(function(){}); renew(this); } var me = this; setTimeout(function(){ me.dispatchEvent(new G.AnimationPlaybackEvent('cancel', { currentTime: null })); }, 0); }
  reverse(){ this[F].rate = -this[F].rate; var d = this[F]; if (d.state !== 'running') this.play(); else { d.held = this.currentTime; d.at = H.now(); plan(this); } }
  updatePlaybackRate(v){ var d = this[F]; d.held = this.currentTime || 0; d.at = H.now(); d.rate = +v; if (d.state === 'running') plan(this); }
  commitStyles(){ var e = this[F].e; if (e && e.target) put(e.target, last(this)); } persist(){}
}
handlers(Animation, ['finish', 'cancel', 'remove']);
function renew(a){ var d = a[F]; d.done = new Promise(function(ok, no){ d.ok = ok; d.no = no; }); }
function lasts(a){ var e = a[F].e; return e ? Math.max(0, e.getComputedTiming().endTime) : 0; }
function plan(a){ var d = a[F], left = d.rate < 0 ? a.currentTime / -d.rate : d.rate > 0 ? (lasts(a) - a.currentTime) / d.rate : Infinity; clearTimeout(d.t); if (left < 1e9) d.t = setTimeout(function(){ d.held = d.rate < 0 ? 0 : lasts(a); end(a); }, Math.max(0, left)); }
function last(a){ var e = a[F].e, k = e ? e.getKeyframes() : [], t = e ? e.getTiming() : {}, back = a[F].rate < 0 !== /^(reverse|alternate-reverse)$/.test(t.direction) !== (/^alternate/.test(t.direction) && t.iterations % 2 === 0), x = k[back ? 0 : k.length - 1] || {}, o = {}; Object.keys(x).forEach(function(p){ if (!/^(offset|easing|composite|computedOffset)$/.test(p)) o[p === 'cssOffset' ? 'offset' : p === 'cssFloat' ? 'float' : p] = x[p]; }); return o; }
function put(e, o){ Object.keys(o).forEach(function(p){ if (p.slice(0, 2) === '--') e.style.setProperty(p, o[p]); else e.style[p] = o[p]; }); }
function end(a){ var d = a[F], e = d.e; d.state = 'finished'; alive.delete(a); if (e && e.target && /^(forwards|both)$/.test(e.getTiming().fill)) { var o = last(a); d.old = {}; Object.keys(o).forEach(function(p){ d.old[p] = e.target.style[p]; }); put(e.target, o); } d.ok(a); setTimeout(function(){ a.dispatchEvent(new G.AnimationPlaybackEvent('finish', { currentTime: d.held })); }, 0); }
function undo(a){ var d = a[F]; if (d.old && d.e && d.e.target) put(d.e.target, d.old); d.old = null; }
class AnimationTimeline { constructor(k){ guard(k); } get currentTime(){ return H.now(); } } class DocumentTimeline extends AnimationTimeline { constructor(){ super(secret); } }
class AnimationPlaybackEvent extends Event { constructor(t, o){ super(t, o); this.currentTime = o && o.currentTime !== undefined ? o.currentTime : null; this.timelineTime = null; } }
var line = new DocumentTimeline();
function animate(e, k, o){ var a = new Animation(new KeyframeEffect(e, k, o), line); if (o && typeof o === 'object' && o.id) a.id = String(o.id); a.play(); return a; }
function animations(e, deep){ return Array.from(alive).filter(function(a){ var t = a.effect && a.effect.target; return t && (e === document || t === e || deep && e.contains(t)); }); }

// --- Compresión -------------------------------------------------------------
function packer(name, work){ return class extends TransformStream { constructor(f){ f = String(f); if (!/^(gzip|deflate|deflate-raw)$/.test(f)) throw new TypeError("Failed to construct '" + name + "': Unsupported compression format: '" + f + "'"); var l = []; super({ transform(v){ if (!ArrayBuffer.isView(v) && !(v instanceof ArrayBuffer)) throw new TypeError('The provided value is not of type \'(ArrayBuffer or ArrayBufferView)\''); l.push(bytesOf(v).slice()); }, flush(c){ var n = 0, at = 0; l.forEach(function(b){ n += b.length; }); var all = new Uint8Array(n); l.forEach(function(b){ all.set(b, at); at += b.length; }); var r = H[work](f, all); if (!r) throw new TypeError('The compressed data was not valid: incorrect header check.'); if (r.length) c.enqueue(r); } }); } }; }
var CompressionStream = packer('CompressionStream', 'pack'), DecompressionStream = packer('DecompressionStream', 'unpack');
Object.defineProperty(CompressionStream, 'name', { value: 'CompressionStream' }); Object.defineProperty(DecompressionStream, 'name', { value: 'DecompressionStream' });

// --- Permisos ---------------------------------------------------------------
// Lo que Toby deja hacer de verdad. Nada se pregunta: o se puede, o no.
var ALLOWED = { 'clipboard-write': 'granted', 'clipboard-read': 'denied', 'storage-access': 'granted', 'persistent-storage': 'granted', geolocation: 'denied', notifications: 'denied', push: 'denied', camera: 'denied', microphone: 'denied', midi: 'denied', 'background-sync': 'denied', accelerometer: 'denied', gyroscope: 'denied', magnetometer: 'denied', 'screen-wake-lock': 'denied' };
class PermissionStatus extends EventTarget { constructor(k, n, s){ super(); guard(k); hide(this, F, { n: n, s: s }); } get name(){ return this[F].n; } get state(){ return this[F].s; } }
handlers(PermissionStatus, ['change']);
class Permissions { constructor(k){ guard(k); } query(o){ return new Promise(function(ok){ if (!o || typeof o !== 'object') throw new TypeError("Failed to execute 'query' on 'Permissions': parameter 1 is not of type 'object'."); var n = String(o.name), s = Object.prototype.hasOwnProperty.call(ALLOWED, n) ? ALLOWED[n] : null; if (s === null) throw new TypeError("Failed to execute 'query' on 'Permissions': Failed to read the 'name' property from 'PermissionDescriptor': The provided value '" + n + "' is not a valid enum value of type PermissionName."); ok(new PermissionStatus(secret, n, s)); }); } }

// --- Cookies con promesas ---------------------------------------------------
class CookieChangeEvent extends Event { constructor(t, o){ super(t, o); this.changed = Object.freeze([].concat(o && o.changed || [])); this.deleted = Object.freeze([].concat(o && o.deleted || [])); } }
function plain(s, w){ s = String(s); if (/[\0-\x1f\x7f;]/.test(s)) throw new TypeError('Cookie ' + w + " cannot contain ';' or control characters"); return s; }
class CookieStore extends EventTarget {
  constructor(k){ super(); guard(k); }
  getAll(o){ return new Promise(function(ok){ var n = o === undefined ? undefined : typeof o === 'object' ? o.name : String(o); ok(document.cookie.split('; ').filter(Boolean).map(function(c){ var i = c.indexOf('='); return i < 0 ? { name: '', value: c } : { name: c.slice(0, i), value: c.slice(i + 1) }; }).filter(function(c){ return n === undefined || c.name === n; })); }); }
  get(o){ if (o === undefined) return Promise.reject(new TypeError("Failed to execute 'get' on 'CookieStore': CookieStoreGetOptions must not be empty")); return this.getAll(o).then(function(l){ return l[0] || null; }); }
  set(o, v){ var me = this; return new Promise(function(ok){ if (typeof o !== 'object') o = { name: o, value: v }; var n = plain(o.name, 'name'), x = plain(o.value, 'value'), end = o.expires === undefined || o.expires === null ? '' : '; Expires=' + new Date(+o.expires).toUTCString(); if (/=/.test(n)) throw new TypeError("Cookie name cannot contain '='"); document.cookie = n + '=' + x + end + '; Path=' + plain(o.path || '/', 'path') + (o.domain ? '; Domain=' + plain(o.domain, 'domain') : '') + '; SameSite=' + (o.sameSite || 'strict') + '; Secure'; setTimeout(function(){ me.dispatchEvent(new CookieChangeEvent('change', { changed: [{ name: n, value: x }] })); }, 0); ok(); }); }
  delete(o){ var me = this; return new Promise(function(ok){ if (typeof o !== 'object') o = { name: o }; var n = plain(o.name, 'name'); document.cookie = n + '=; Max-Age=0; Path=' + plain(o.path || '/', 'path') + (o.domain ? '; Domain=' + plain(o.domain, 'domain') : '') + '; Secure'; setTimeout(function(){ me.dispatchEvent(new CookieChangeEvent('change', { deleted: [{ name: n, value: undefined }] })); }, 0); ok(); }); }
}
handlers(CookieStore, ['change']);
var out = { AnimationEffect, KeyframeEffect, Animation, AnimationTimeline, DocumentTimeline, AnimationPlaybackEvent, CompressionStream, DecompressionStream, PermissionStatus, Permissions, CookieChangeEvent, CookieStore };
Object.keys(out).forEach(function(k){ named(out[k]); });
return { classes: out, watch: watch, animate: animate, animations: animations, line: line, permissions: new Permissions(secret), cookieStore: new CookieStore(secret) };
})
