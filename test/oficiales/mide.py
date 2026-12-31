# Pasa las pruebas oficiales de JavaScript (test262) y apunta las que fallan.
# python3 mide.py [patrón] [salida]. Cada proceso, con 1,5 GB como mucho.
import subprocess,os,sys,re,select,collections,concurrent.futures as cf
R=os.environ.get('OFICIALES','/dev/shm/t262'); BIN=os.environ.get('CARGO_TARGET_DIR','/dev/shm/toby-oficiales')+'/release/oficiales'; pat=sys.argv[1] if len(sys.argv)>1 else ''; out=sys.argv[2] if len(sys.argv)>2 else 'r.txt'
SK={'Temporal','ShadowRealm','Atomics','Atomics.pause','Atomics.waitAsync','SharedArrayBuffer','tail-call-optimization','decorators','source-phase-imports','source-phase-imports-module-source','import-defer','explicit-resource-management','import-text','import-bytes','immutable-arraybuffer','await-dictionary','joint-iteration','iterator-sequencing','IsHTMLDDA','legacy-regexp','cross-realm','CanBlockIsFalse','CanBlockIsTrue','dynamic-import','import-attributes','json-modules','arbitrary-module-namespace-names','canonical-tz','export-star-as-namespace-from-module','top-level-await','nonextensible-applies-to-private','AggregateError_'}
J=[];sk=0
for d,_,fs in os.walk(R+'/test'):
  for f in fs:
    p=d+'/'+f
    if not f.endswith('.js') or '_FIXTURE' in f or not re.search(pat,p[len(R)+6:]): continue
    t=open(p,encoding='utf8',errors='ignore').read(); m=t[t.find('/*---'):t.find('---*/')]
    fe=re.search(r'features:\s*(\[[^\]]*\]|(\n\s*- .*)+)',m); fe=set(re.findall(r'[\w.\-]+',fe[1])) if fe else set()
    fl=re.search(r'flags:\s*\[([^\]]*)\]',m); fl=fl[1] if fl else ''
    if fe&SK or 'module' in fl or 'detachArrayBuffer' in t: sk+=1;continue
    if 'onlyStrict' in fl: J.append('s '+p)
    elif 'noStrict' in fl or 'raw' in fl: J.append('n '+p)
    else: J+=['n '+p,'s '+p]
J.sort()
def work(L):
  res={}
  while L:
    pr=subprocess.Popen(['prlimit','--as=1500000000',BIN,R],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL)
    import threading
    def feed(data=('\n'.join(L)+'\n').encode()):
      try: pr.stdin.write(data);pr.stdin.close()
      except Exception: pass
    threading.Thread(target=feed,daemon=True).start()
    cur=None;buf=b'';why='cae'
    while True:
      r,_,_=select.select([pr.stdout],[],[],20)
      if not r: why='colgado';pr.kill();break
      b=os.read(pr.stdout.fileno(),65536)
      if not b: break
      buf+=b;*ls,buf=buf.split(b'\n')
      for l in ls:
        l=l.decode('utf8','replace')
        if l.startswith('> '): cur=l[2:]
        elif cur: res[cur]=l;cur=None
    pr.wait()
    if cur: res[cur]='no '+why.upper()
    n=len([1 for x in L if x in res]); L=[x for x in L if x not in res]
    if not cur and not n: break
  return res
ch=[J[i:i+150] for i in range(0,len(J),150)];res={}
with cf.ThreadPoolExecutor(4) as ex:
  for r in ex.map(work,ch): res.update(r)
ok=sum(v=='ok' for v in res.values());print('total',len(res),'ok',ok,'mal',len(res)-ok,'%.2f%%'%(100*ok/max(1,len(res))),'saltadas',sk)
with open(out,'w') as f:
  for k in sorted(res):
    if res[k]!='ok': f.write(k[:2]+k[2+len(R)+6:]+' | '+res[k][3:]+'\n')
