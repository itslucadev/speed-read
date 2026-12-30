"""Round trip against a throwaway BookOrbit: our words -> its reader and KOReader sync, and its page turns -> our words."""
import base64,glob,hashlib,json,random,re,sys,time,urllib.request,zipfile
from html.parser import HTMLParser
from xml.etree import ElementTree as ET
from playwright.sync_api import sync_playwright
S=json.load(open('/tmp/srd/state.json')); O='http://localhost:3917'; A=O+'/api/v1'
book=int(sys.argv[1]); w,h=int(sys.argv[2]),int(sys.argv[3]); epub=sys.argv[4]; N=int(sys.argv[5])
def api(m,p,b=None,raw=False,h={}):
    r=urllib.request.Request(A+p,method=m,data=None if b is None else json.dumps(b).encode(),headers={'Content-Type':'application/json','X-Api-Key':S['k'],**h} if 'x-auth-user' not in h else h)
    with urllib.request.urlopen(r,timeout=20) as x: t=x.read()
    return t.decode() if raw else (json.loads(t) if t else None)
info=api('GET',f'/epub/{book}/info'); size={m['href']:m['size'] for m in info['manifest']}
sp=info['spine']; docs=[api('GET',f"/epub/{book}/file/{s['href']}",raw=True) for s in sp]; sizes=[size[s['href']] for s in sp]
d=open(epub,'rb').read(); md=hashlib.md5()
for i in range(-1,11):
    o=1024<<(2*i) if i>=0 else 0
    if o>=len(d): break
    md.update(d[o:o+1024])
docid=md.hexdigest(); KO={'x-auth-user':'kotest','x-auth-key':hashlib.md5(b'Kotest1234').hexdigest(),'accept':'application/vnd.koreader.v1+json'}
def xp_text(xp):
    """Independent resolver for KOReader's /body/DocFragment[n]/body/.../text()[k].offset"""
    m=re.match(r'/body/DocFragment\[(\d+)\]/body(.*?)(?:\.(\d+))?$',xp); root=ET.fromstring(re.sub(r'<!DOCTYPE[^>]*>','',docs[int(m[1])-1]).replace('&nbsp;','\u00a0'))
    ns='{http://www.w3.org/1999/xhtml}'; el=root.find(ns+'body'); text=None
    for st in [x for x in m[2].split('/') if x]:
        t,k=re.match(r'([\w()]+)(?:\[(\d+)\])?',st).groups(); k=int(k or 1)
        if t=='text()': text=[x for x in [el.text]+[c.tail for c in el] if x and x.strip()][k-1]
        else: el=[c for c in el if c.tag==ns+t][k-1]
    return (text if text is not None else ''.join(el.itertext())),int(m[3] or 0)
src=lambda f:open(__file__.rsplit('/',2)[0]+'/src/'+f).read()
u=lambda s:'data:text/javascript;base64,'+base64.b64encode(s.encode()).decode()
mod=u(src('position.js').replace('./vendor/epubcfi.js',u(src('vendor/epubcfi.js'))))
squash=lambda s:re.sub(r'\s+','',s)
VIEW='''document.querySelector('foliate-view')'''
fails=[]
with sync_playwright() as p:
    b=p.webkit.launch(); ours=b.new_page(); ours.goto('about:blank')
    counts=ours.evaluate('''async([m,docs])=>{window.P=await import(m);window.D=docs.map(t=>new DOMParser().parseFromString(t,'application/xhtml+xml'));window.W=D.map(d=>P.wordsOf(d));return W.map(w=>w.length)}''',[mod,docs])
    # every word: word -> CFI -> same word
    off=ours.evaluate('''()=>{let bad=0;W.forEach((ws,s)=>{const step=Math.max(1,Math.floor(ws.length/1500));for(let i=0;i<ws.length;i+=step){const c=P.cfiOf(D[s],s,ws[i]);if(P.sectionOf(c)!==s||P.wordIndexAt(D[s],ws,c)!==i)bad++}});return bad}''')
    print(f'book {book}: words per chapter {counts}, own round trip mismatches {off}'); fails+=['own']*bool(off)
    c=b.new_context(viewport={'width':w,'height':h}); r=c.request.post(A+'/auth/login',data={'username':'tester','password':S['pw']}); assert r.ok
    random.seed(book); long=[i for i,n in enumerate(counts) if n>300]
    picks=[(random.choice(long),random.random()) for _ in range(N)]+[(long[0],0),(long[-1],.9999)]
    def visible(g):
        for _ in range(75):
            if g.evaluate(f"!!{VIEW}?.lastLocation?.range"): break
            g.wait_for_timeout(200)
        else: g.screenshot(path=f'/tmp/srd/stuck-{book}.png'); raise SystemExit('reader did not open: '+g.url)
        g.wait_for_timeout(700)
        return g.evaluate(f"({VIEW}).lastLocation.range.toString()")
    for s,f in picks:
        i=int(f*counts[s]); x=ours.evaluate('([s,i])=>({cfi:P.cfiOf(D[s],s,W[s][i]),next:W[s].slice(i,i+6).map(w=>w.text).join(" ")})',[s,i])
        pct=ours.evaluate('([z,s,f])=>P.percentageOf(z,s,f)',[sizes,s,i/counts[s]])
        res=api('PUT','/reading-progress',{'writes':[{'fileId':book,'percentage':round(pct,3),'text':{'cfi':x['cfi']}}]})['results'][0]
        saved=res['progress']['text']['cfi']==x['cfi'] and res['status']=='saved'
        ko=json.loads(api('GET','/koreader/syncs/progress/'+docid,raw=True,h=KO)); xp=ko.get('progress'); kt='-'
        if xp:
            t,o=xp_text(xp); at=re.sub(r'\s+',' ',t)[o:] if t.strip() else ''; kt=any(squash(v).startswith(squash(x['next'].split(' ')[0])) for v in (t[o:],at,re.sub(r'\s+',' ',t).lstrip()[o:]))
        g=c.new_page(); g.goto(f'{O}/read/{book}/{book}'); vis=visible(g)
        seen=squash(x['next'].split(' ')[0]) in squash(vis) and g.evaluate('''([v,cfi,w])=>{const el=document.querySelector('foliate-view'),r=el.resolveCFI(cfi),L=el.lastLocation.range,a=r.anchor(L.startContainer.ownerDocument);return a.startContainer.data.slice(a.startOffset).startsWith(w.slice(0,1))&&L.isPointInRange(a.startContainer,a.startOffset)}''',[0,x['cfi'],x['next']])
        rp=g.evaluate(f"({VIEW}).lastLocation.fraction*100"); g.close()
        kept=api('GET',f'/reading-progress?fileId={book}')['items'][0]['text']['cfi']==x['cfi']
        ok=saved and seen and kept and kt is True
        if not ok: fails.append(x['next'])
        print(f"  {'ok  ' if ok else 'FAIL'} ch{s} {i:>6} saved={saved} page={seen} koreader={kt} kept={kept} pct {pct:.2f}/{rp:.2f} | {x['next'][:38]} {'' if ok else x['cfi']+' '+str(xp)}")
    # other way: turn pages in BookOrbit, land on the same word
    g=c.new_page(); g.goto(f'{O}/read/{book}/{book}'); visible(g)
    api('PUT','/reading-progress',{'writes':[{'fileId':book,'percentage':10,'text':{'cfi':ours.evaluate('s=>P.cfiOf(D[s],s,W[s][200])',long[0])}}]}); g.reload(); visible(g)
    for turn in range(3):
        shown=lambda: g.evaluate(f"({VIEW}).lastLocation.cfi")
        for _ in range(turn+1):
            old=shown()
            for _ in range(20):
                g.keyboard.press('ArrowRight'); g.wait_for_timeout(400)
                if shown()!=old: break
            else: raise SystemExit('page did not turn')
        g.wait_for_timeout(500); want=shown()
        for _ in range(30):
            cfi=api('GET',f'/reading-progress?fileId={book}')['items'][0]['text']['cfi']
            if cfi==want: break
            g.wait_for_timeout(200)
        vis=g.evaluate(f"({VIEW}).lastLocation.range.toString()")
        got=ours.evaluate('c=>{const s=P.sectionOf(c),i=P.wordIndexAt(D[s],W[s],c);return W[s].slice(i,i+5).map(w=>w.text).join(" ")}',cfi)
        pos=squash(got).find(squash(vis)[:10]); ok=0<=pos<len(got.split(' ')[0]); fails+=[] if ok else [got]
        print(f"  {'ok  ' if ok else 'FAIL'} turn: page starts {vis.strip()[:34]!r} -> ours {got[:34]!r}")
    b.close()
print('RESULT',book,'PASS' if not fails else f'{len(fails)} failed')
