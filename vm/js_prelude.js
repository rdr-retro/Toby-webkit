(function(){
  function text(v){ return v === null || v === undefined ? '' : String(v); }
  function pairs(h){
    var out = [];
    if (!h) return out;
    if (Array.isArray(h)) { h.forEach(function(p){ out.push([String(p[0]), String(p[1])]); }); return out; }
    if (h.__list) { h.__list.forEach(function(p){ out.push([p[0], p[1]]); }); return out; }
    if (typeof h.forEach === 'function') { h.forEach(function(v, k){ out.push([String(k), String(v)]); }); return out; }
    Object.keys(h).forEach(function(k){ out.push([k, String(h[k])]); });
    return out;
  }
  function received(raw){
    var list = [];
    raw.split('\n').forEach(function(line){
      var at = line.indexOf(':');
      if (at > 0) list.push([line.slice(0, at).trim().toLowerCase(), line.slice(at + 1).trim()]);
    });
    return list;
  }
  function find(list, name){
    name = String(name).toLowerCase();
    var got = list.filter(function(p){ return p[0].toLowerCase() === name; }).map(function(p){ return p[1]; });
    return got.length ? got.join(', ') : null;
  }
  // Contenido de una petición y el tipo que le corresponde.
  function payload(body, headers){
    if (body === null || body === undefined) return null;
    var kind = '';
    if (typeof body === 'string') kind = 'text/plain;charset=UTF-8';
    else if (body.__list) { kind = 'application/x-www-form-urlencoded;charset=UTF-8'; body = body.__list.map(function(p){ return encodeURIComponent(p[0]) + '=' + encodeURIComponent(text(p[1])); }).join('&'); }
    else { if (body instanceof URLSearchParams) kind = 'application/x-www-form-urlencoded;charset=UTF-8'; body = String(body); }
    if (kind && find(headers, 'content-type') === null) headers.push(['Content-Type', kind]);
    return body;
  }

  function XHR(){
    this.readyState = 0; this.status = 0; this.statusText = ''; this.responseText = ''; this.response = '';
    this.responseType = ''; this.responseURL = ''; this.timeout = 0; this.withCredentials = false;
    this.__sent = []; this.__got = []; this.__on = {}; this.__id = 0;
    this.upload = { addEventListener: function(){}, removeEventListener: function(){} };
  }
  XHR.UNSENT = 0; XHR.OPENED = 1; XHR.HEADERS_RECEIVED = 2; XHR.LOADING = 3; XHR.DONE = 4;
  var x = XHR.prototype;
  x.UNSENT = 0; x.OPENED = 1; x.HEADERS_RECEIVED = 2; x.LOADING = 3; x.DONE = 4;
  x.open = function(method, url){ this.__method = String(method).toUpperCase(); this.__url = String(url); this.__sent = []; this.readyState = 1; this.__fire('readystatechange'); };
  x.setRequestHeader = function(k, v){ this.__sent.push([String(k), String(v)]); };
  x.addEventListener = function(kind, f){ (this.__on[kind] = this.__on[kind] || []).push(f); };
  x.removeEventListener = function(kind, f){ this.__on[kind] = (this.__on[kind] || []).filter(function(g){ return g !== f; }); };
  x.getResponseHeader = function(k){ return find(this.__got, k); };
  x.getAllResponseHeaders = function(){ return this.__got.map(function(p){ return p[0] + ': ' + p[1] + '\r\n'; }).join(''); };
  x.overrideMimeType = function(){};
  x.__fire = function(kind){
    var self = this, e = { type: kind, target: this, currentTarget: this, loaded: this.responseText.length, total: 0, lengthComputable: false, preventDefault: function(){}, stopPropagation: function(){} };
    var all = (this.__on[kind] || []).slice();
    if (typeof this['on' + kind] === 'function') all.unshift(this['on' + kind]);
    all.forEach(function(f){ if (typeof f === 'function') f.call(self, e); else if (f && f.handleEvent) f.handleEvent(e); });
  };
  x.abort = function(){ if (this.__id) { __net_abort(this.__id); this.__id = 0; this.readyState = 0; this.__fire('abort'); this.__fire('loadend'); } };
  x.send = function(body){
    var self = this, headers = this.__sent.slice(), data = payload(body, headers);
    this.__id = __net(this.__method, this.__url, headers, data, this.withCredentials ? 2 : 1, function(bad, status, message, url, raw, answer){
      self.__id = 0;
      if (bad) { self.readyState = 4; self.__fire('readystatechange'); self.__fire('error'); self.__fire('loadend'); return; }
      self.status = status; self.statusText = message; self.responseURL = url; self.__got = received(raw);
      self.readyState = 2; self.__fire('readystatechange');
      self.responseText = answer; self.response = answer;
      if (self.responseType === 'json') { try { self.response = JSON.parse(answer); } catch (e) { self.response = null; } }
      else if (self.responseType === 'arraybuffer') self.response = new TextEncoder().encode(answer).buffer;
      self.readyState = 4; self.__fire('readystatechange'); self.__fire('load'); self.__fire('loadend');
    });
  };
  window.XMLHttpRequest = XHR;

  function answer(status, message, url, list, body){
    return {
      ok: status >= 200 && status < 300, status: status, statusText: message, url: url, type: 'basic', redirected: false, bodyUsed: false, body: null,
      headers: { __list: list, get: function(k){ return find(list, k); }, has: function(k){ return find(list, k) !== null; }, forEach: function(f){ list.forEach(function(p){ f(p[1], p[0]); }); } },
      text: function(){ return Promise.resolve(body); },
      json: function(){ return new Promise(function(ok){ ok(JSON.parse(body)); }); },
      arrayBuffer: function(){ return Promise.resolve(new TextEncoder().encode(body).buffer); },
      clone: function(){ return answer(status, message, url, list, body); }
    };
  }
  window.fetch = function(input, init){
    init = init || {};
    var from = input && typeof input === 'object' && input.url ? input : null;
    var headers = pairs(init.headers || from && from.headers);
    var data = payload(init.body !== undefined ? init.body : null, headers);
    var creds = init.credentials || from && from.credentials || 'same-origin';
    return new Promise(function(ok, no){
      var id = __net(String(init.method || from && from.method || 'GET').toUpperCase(), from ? from.url : String(input), headers, data, creds === 'omit' ? 0 : creds === 'include' ? 2 : 1,
        function(bad, status, message, url, raw, body){
          if (bad) no(new TypeError('Failed to fetch')); else ok(answer(status, message, url, received(raw), body));
        });
      if (init.signal && init.signal.addEventListener) init.signal.addEventListener('abort', function(){ __net_abort(id); no(init.signal.reason || new Error('Aborted')); });
    });
  };

  // Un intervalo es un temporizador que se vuelve a poner.
  var running = {};
  window.setInterval = function(f, ms){
    var rest = Array.prototype.slice.call(arguments, 2), id;
    function step(){ running[id] = setTimeout(step, Math.max(4, Number(ms) || 0)); f.apply(window, rest); }
    id = setTimeout(step, Math.max(4, Number(ms) || 0));
    running[id] = id;
    return id;
  };
  window.clearInterval = window.clearTimeout = (function(stop){ return function(id){ if (id in running) { stop(running[id]); delete running[id]; } else stop(id); }; })(window.clearTimeout);

  // Lo que falta en los tipos básicos.
  function add(to, all){ if (to) Object.keys(all).forEach(function(k){ if (to[k] === undefined) to[k] = all[k]; }); }
  add(String, {
    fromCodePoint: function(){ var out = ''; for (var i = 0; i < arguments.length; i++) { var c = Number(arguments[i]); if (!(c >= 0 && c <= 0x10ffff) || c % 1) throw new RangeError('Invalid code point ' + arguments[i]); out += c > 0xffff ? String.fromCharCode(0xd800 + ((c - 0x10000) >> 10), 0xdc00 + ((c - 0x10000) & 0x3ff)) : String.fromCharCode(c); } return out; }
  });
  add(Math, {
    sinh: function(x){ return (Math.exp(x) - Math.exp(-x)) / 2; }, cosh: function(x){ return (Math.exp(x) + Math.exp(-x)) / 2; },
    tanh: function(x){ if (x > 20) return 1; if (x < -20) return -1; var a = Math.exp(x), b = Math.exp(-x); return (a - b) / (a + b); },
    asinh: function(x){ return x < 0 ? -Math.asinh(-x) : x === Infinity ? x : Math.log(x + Math.sqrt(x * x + 1)); }, acosh: function(x){ return Math.log(x + Math.sqrt(x * x - 1)); }, atanh: function(x){ return Math.log((1 + x) / (1 - x)) / 2; },
    expm1: function(x){ return Math.abs(x) < 1e-5 ? x + x * x / 2 : Math.exp(x) - 1; }, log1p: function(x){ return Math.abs(x) < 1e-5 ? x - x * x / 2 : Math.log(1 + x); }
  });
  add(Object, {
    hasOwn: function(o, k){ return Object.prototype.hasOwnProperty.call(o, k); },
    getOwnPropertySymbols: function(){ return []; },
    getOwnPropertyDescriptors: function(o){ var out = {}; Object.getOwnPropertyNames(o).forEach(function(k){ out[k] = Object.getOwnPropertyDescriptor(o, k); }); return out; }
  });
  add(Promise, {
    allSettled: function(list){ return Promise.all(Array.from(list).map(function(p){ return Promise.resolve(p).then(function(v){ return { status: 'fulfilled', value: v }; }, function(e){ return { status: 'rejected', reason: e }; }); })); },
    any: function(list){ return new Promise(function(ok, no){ var all = Array.from(list), left = all.length, bad = []; if (!left) no(new Error('All promises were rejected')); all.forEach(function(p, i){ Promise.resolve(p).then(ok, function(e){ bad[i] = e; if (!--left) { var x = new Error('All promises were rejected'); x.errors = bad; no(x); } }); }); }); }
  });
  add(Array.prototype, {
    findLast: function(f, t){ for (var i = this.length - 1; i >= 0; i--) if (f.call(t, this[i], i, this)) return this[i]; },
    findLastIndex: function(f, t){ for (var i = this.length - 1; i >= 0; i--) if (f.call(t, this[i], i, this)) return i; return -1; },
    lastIndexOf: function(v){ for (var i = this.length - 1; i >= 0; i--) if (this[i] === v) return i; return -1; },
    reduceRight: function(f, v){ var i = this.length - 1; if (arguments.length < 2) v = this[i--]; for (; i >= 0; i--) v = f(v, this[i], i, this); return v; },
    toSorted: function(f){ return this.slice().sort(f); }, toReversed: function(){ return this.slice().reverse(); }
  });
})();
