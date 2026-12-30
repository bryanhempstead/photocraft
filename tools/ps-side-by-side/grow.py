"""Which rule Grow and Similar follow in Photoshop: its picks on a made picture against three candidates."""
import json,subprocess,os,random
import numpy as np
from PIL import Image
H=os.path.abspath(os.path.dirname(os.path.abspath(__file__))+'/../../target/ps-side-by-side/grow')+'/'; os.makedirs(H,exist_ok=True)
random.seed(4); im=Image.new('RGB',(200,200)); p=im.load()
for y in range(200):
    for x in range(200):
        if y<50: p[x,y]=(x,x,x)
        elif y<100: p[x,y]=(x,100,200-x)
        elif y<150: p[x,y]=tuple(random.randint(60,140) for _ in 'rgb')
        else:
            v=random.randint(80,120); p[x,y]=(v,v+random.randint(-10,10),v+random.randint(-10,10))
im.save(H+'g.png')
R=lambda x,y,w=2,h=2:[[x,y],[x+w,y],[x+w,y+h],[x,y+h]]
C=[('two grays',[R(50,10),R(150,10)],10,'similar'),('two grays grow',[R(50,10),R(150,10)],10,'grow'),('ramp2',[R(50,60),R(120,60)],10,'similar'),
('rgb noise',[R(20,110,3,3)],20,'similar'),('rgb noise 1',[R(60,120,1,1)],30,'similar'),('rgb noise 2',[R(20,110,1,1),R(90,130,1,1)],10,'similar'),('rgb noise grow',[R(20,110,3,3)],25,'grow'),
('gray noise',[R(20,170,3,3)],5,'similar'),('gray noise grow',[R(20,170,3,3)],8,'grow'),('gray noise 0',[R(20,170,4,4)],0,'similar'),('one',[R(20,170,1,1)],8,'similar')]
json.dump(C,open(H+'c.json','w'))
js='''var u=app.preferences.rulerUnits;app.preferences.rulerUnits=Units.PIXELS;var C=%s,log='';
var d=app.open(new File('%sg.png'));
for(var i=0;i<C.length;i++){try{var q=C[i];var h=d.activeHistoryState;
for(var k=0;k<q[1].length;k++)d.selection.select(q[1][k],k?SelectionType.EXTEND:SelectionType.REPLACE,0,false);
if(q[3]=='grow')d.selection.grow(q[2],false);else d.selection.similar(q[2],false);
var sel=d.channels.add();d.selection.store(sel);d.selection.deselect();
d.activeChannels=[sel];d.selection.selectAll();d.selection.copy();var n=app.documents.add(200,200,72,'m',NewDocumentMode.GRAYSCALE,DocumentFill.WHITE);n.paste();n.flatten();n.saveAs(new File('%sg_'+i+'.png'),new PNGSaveOptions(),true);n.close(SaveOptions.DONOTSAVECHANGES);d.activeHistoryState=h}catch(e){log+=C[i][0]+' '+e+'\\n'}}
d.close(SaveOptions.DONOTSAVECHANGES);app.preferences.rulerUnits=u;'done '+log'''%(json.dumps(C),H,H)
open(H+'g.jsx','w').write(js)
subprocess.run(['open','-g','-b','com.adobe.Photoshop'])
r=subprocess.run(['osascript','-e','with timeout of 200 seconds','-e','tell application id "com.adobe.Photoshop" to do javascript file (POSIX file "%sg.jsx")'%H,'-e','end timeout'],capture_output=True,text=True); print(r.stdout,r.stderr)
a=np.array(Image.open(H+'g.png')).astype(int); r,g,b=a[...,0],a[...,1],a[...,2]; h=lambda d:2*(d>>1)
f7=np.stack([r,g,b,h(r-g),h(g-b),h(b-r)],-1)
def flood(ok,seed):
    out=seed.copy(); st=list(zip(*np.nonzero(seed)))
    while st:
        y,x=st.pop()
        for dy,dx in((0,1),(1,0),(0,-1),(-1,0)):
            j,i=y+dy,x+dx
            if 0<=j<200 and 0<=i<200 and ok[j,i] and not out[j,i]: out[j,i]=1; st.append((j,i))
    return out
for i,(n,R,t,k) in enumerate(json.load(open(H+'c.json'))):
    ps=np.array(Image.open(H+'g_%d.png'%i).convert('L'))>127; s=np.zeros((200,200),bool)
    for q in R: s[q[0][1]:q[2][1],q[0][0]:q[2][0]]=1
    res=[]
    for nm,f in(('rgb',a),('f7',f7)):
        for m,ok in(('range',((f>=f[s].min(0)-t)&(f<=f[s].max(0)+t)).all(-1)),('each',np.any([np.abs(f-v).max(-1)<=t for v in f[s]],0)),('mean',np.abs(f-f[s].mean(0)).max(-1)<=t)):
            o=flood(ok,s) if k=='grow' else ok|s
            res.append('%s %s %d'%(nm,m,(o!=ps).sum()))
    print('%-16s start %d ps %d | wrong: '%(n,s.sum(),ps.sum()),' · '.join(res))
