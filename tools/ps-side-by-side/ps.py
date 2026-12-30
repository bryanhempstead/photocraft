import json,subprocess,sys,os
HERE=os.path.dirname(os.path.abspath(__file__)); H=HERE+'/../../target/ps-side-by-side'; H=os.path.abspath(H); os.makedirs(H+'/fmt',exist_ok=True)
import hashlib,time
D=H+'/pscache'; os.makedirs(D,exist_ok=True)
def path(c): return D+'/'+hashlib.sha1(json.dumps(c[1]).encode()).hexdigest()
def run(cases):
    sv=lambda c:any(str(t[0]).startswith('save') for t in c[1])
    need=[c for c in cases if sv(c) or not os.path.exists(path(c))]
    for i in range(0,len(need),6): ask(need[i:i+6])
    return [json.load(open(path(c))) for c in cases]
def ask(cases):
    js='#include "%s/steps.jsx"\nvar u0=app.preferences.rulerUnits;app.preferences.rulerUnits=Units.PIXELS;var C=%s,P=%s;for(var q=0;q<C.length;q++){var r=run(C[q][0],C[q][1]);var f=new File(P[q]);f.encoding="UTF-8";f.open("w");f.write(J(r));f.close()}app.preferences.rulerUnits=u0;"ok"'%(HERE,json.dumps(cases),json.dumps([path(c) for c in cases]))
    subprocess.run(['open','-b','com.adobe.Photoshop']); go=H+'/go%d.jsx'%os.getpid(); open(go,'w').write(js); t=time.time()
    r=subprocess.run(['osascript','-e','with timeout of 600 seconds','-e','tell application id "com.adobe.Photoshop" to do javascript file (POSIX file "%s")'%go,'-e','end timeout'],capture_output=True,text=True)
    if r.stdout.strip()!='ok': print('PS:',r.stdout,r.stderr)
    print('  ps %d in %.0fs'%(len(cases),time.time()-t),file=sys.stderr)
