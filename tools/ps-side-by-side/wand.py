import json,subprocess,os,sys
from pc import PC
from PIL import Image,ImageChops
HERE=os.path.dirname(os.path.abspath(__file__)); H=HERE+'/../../target/ps-side-by-side'; H=os.path.abspath(H); os.makedirs(H+'/fmt',exist_ok=True); F=H+'/fmt/'
import shutil; shutil.copy(HERE+'/wand.png',F)
C=[(n,x,y,t,aa,ct,ex) for n,x,y,t,aa,ct,ex in [('disc',45,95,32,1,1,''),('disc noaa',45,95,32,0,1,''),('disc tol10',45,95,10,1,1,''),('disc tol0',45,95,0,0,1,''),('disc all',45,95,32,1,0,''),('gradient',100,21,32,1,1,''),('gradient 10',100,20,10,0,1,''),('noise',50,185,20,0,1,''),('noise aa',50,185,20,1,1,''),('bg',5,120,32,1,1,''),('grow',45,95,10,0,1,'grow'),('similar',45,95,10,0,1,'similar'),('similar noise',50,185,10,0,1,'similar'),('grow noise',50,185,10,0,1,'grow')]]
if '-pc' not in sys.argv:
    js='''var u=app.preferences.rulerUnits;app.preferences.rulerUnits=Units.PIXELS;var C=%s,log='';var c=charIDToTypeID,s=stringIDToTypeID;
app.open(new File('%swand.png'));var d=app.activeDocument;var src=d.activeLayer;
for(var i=0;i<C.length;i++){try{var q=C[i];var h=d.activeHistoryState;
var a=new ActionDescriptor(),r=new ActionReference(),p=new ActionDescriptor();r.putProperty(c('Chnl'),c('fsel'));a.putReference(c('null'),r);p.putUnitDouble(c('Hrzn'),c('#Pxl'),q[1]);p.putUnitDouble(c('Vrtc'),c('#Pxl'),q[2]);a.putObject(c('T   '),c('Pnt '),p);a.putInteger(c('Tlrn'),q[3]);a.putBoolean(c('AntA'),!!q[4]);a.putBoolean(c('Cntg'),!!q[5]);executeAction(c('setd'),a,DialogModes.NO);
if(q[6]=='grow')d.selection.grow(q[3],!!q[4]);if(q[6]=='similar')d.selection.similar(q[3],!!q[4]);
var sel=d.channels.add();sel.kind=ChannelType.MASKEDAREA;d.selection.store(sel);d.selection.deselect();
d.activeChannels=[sel];d.selection.selectAll();d.selection.copy();var n=app.documents.add(200,200,72,'m',NewDocumentMode.GRAYSCALE,DocumentFill.WHITE);n.paste();n.flatten();n.saveAs(new File('%sw_'+i+'_ps.png'),new PNGSaveOptions(),true);n.close(SaveOptions.DONOTSAVECHANGES);d.activeHistoryState=h}catch(e){log+=C[i][0]+' '+e+'\\n'}}
d.close(SaveOptions.DONOTSAVECHANGES);app.preferences.rulerUnits=u;'done '+log'''%(json.dumps(C),F,F)
    open(H+'/wand.jsx','w').write(js); subprocess.run(['open','-b','com.adobe.Photoshop'])
    r=subprocess.run(['osascript','-e','with timeout of 90 seconds','-e','tell application id "com.adobe.Photoshop" to do javascript file (POSIX file "%s/wand.jsx")'%H,'-e','end timeout'],capture_output=True,text=True); print(r.stdout,r.stderr)
p=PC()
for i,(n,x,y,t,aa,ct,ex) in enumerate(C):
    p.call('doc.open',{'path':'wand.png'}); err=''
    try:
        p.ex('select.magicWand',dict(x=x,y=y,tolerance=t,antiAlias=bool(aa),contiguous=bool(ct)))
        if ex: p.ex('select.'+ex,dict(tolerance=t))
        p.ex('layer.new.layer',dict(name='k')); p.ex('edit.fill',dict(contents='color',color='#ffffff')); p.ex('select.deselect')
        d=p.ins(); p.ex('layer.delete',dict(layer=[l['id'] for l in d['layers'] if l['name']!='k'][0]))
    except Exception as e: err=str(e)[:200]
    p.call('doc.save',{'path':'w_%d_pc.png'%i})
    try: a=Image.open(F+'w_%d_ps.png'%i).convert('L')
    except Exception as e: print(n,e,err); continue
    b=Image.open(F+'w_%d_pc.png'%i).convert('RGBA').getchannel('A'); d=ImageChops.difference(a,b); h=d.histogram(); ha,hb=a.histogram(),b.histogram()
    print('%-14s max %3d over8 %5d  selected ps %5d pc %5d'%(n,d.getextrema()[1],sum(h[9:]),sum(ha[128:]),sum(hb[128:])),err)
