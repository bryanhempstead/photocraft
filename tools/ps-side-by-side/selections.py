import json,subprocess,os,sys
from pc import PC
from PIL import Image,ImageChops
HERE=os.path.dirname(os.path.abspath(__file__)); H=HERE+'/../../target/ps-side-by-side'; H=os.path.abspath(H); os.makedirs(H+'/fmt',exist_ok=True); F=H+'/fmt/'
R=lambda *r,m='replace':['rect',list(r),m]
T=lambda *p,m='replace':['poly',[list(x) for x in p],m]
C={'add':[R(20,20,100,100),R(60,60,150,150,m='add')],'sub':[R(20,20,150,150),R(60,60,100,170,m='subtract')],'int':[R(20,20,100,100),R(60,60,150,150,m='intersect')],
'int none':[R(20,20,50,50),R(60,60,150,150,m='intersect')],
'ell':[['ell',[20,40,160,130],'replace']],'ell sub':[R(20,20,150,150),['ell',[60,60,190,190],'subtract']],
'poly':[T((20,20),(170,60),(90,160))],'poly add':[R(20,20,80,80),T((60,60),(170,60),(90,160),m='add')],
'expand':[R(40,40,120,120),['mod','expand',10]],'contract':[R(40,40,120,120),['mod','contract',10]],'expand ell':[['ell',[40,40,150,150],'replace'],['mod','expand',7]],
'smooth':[R(40,40,120,120),['mod','smooth',10]],'border':[R(40,40,120,120),['mod','border',10]],'feather':[R(40,40,140,140),['mod','feather',8]],
'inverse':[R(40,40,120,120),['mod','inverse',0]],'expand edge':[R(0,0,60,60),['mod','expand',10]],'contract edge':[R(0,0,60,60),['mod','contract',10]]}
if __name__=='__main__':
    js='''#include "%s/steps.jsx"
var u=app.preferences.rulerUnits;app.preferences.rulerUnits=Units.PIXELS;var C=%s,log='';
var ST={replace:SelectionType.REPLACE,add:SelectionType.EXTEND,subtract:SelectionType.DIMINISH,intersect:SelectionType.INTERSECT};
function ell(r,m){var c=charIDToTypeID,d=new ActionDescriptor(),f=new ActionReference(),e=new ActionDescriptor();f.putProperty(c('Chnl'),c('fsel'));d.putReference(c('null'),f);
var k=['Left','Top ','Rght','Btom'];for(var i=0;i<4;i++)e.putUnitDouble(c(k[i]),c('#Pxl'),r[i]);d.putObject(c('T   '),c('Elps'),e);d.putBoolean(c('AntA'),true);
executeAction(c({replace:'setd',add:'AddT',subtract:'SbtF',intersect:'IntW'}[m]),d,DialogModes.NO)}
for(var i=0;i<C.length;i++){try{app.documents.add(200,200,72,'s',NewDocumentMode.RGB,DocumentFill.TRANSPARENT);var d=app.activeDocument,s=d.selection;
for(var j=0;j<C[i][1].length;j++){var o=C[i][1][j];if(o[0]=='rect'){var r=o[1];s.select([[r[0],r[1]],[r[2],r[1]],[r[2],r[3]],[r[0],r[3]]],ST[o[2]],0,false)}
else if(o[0]=='ell')ell(o[1],o[2]);else if(o[0]=='poly')s.select(o[1],ST[o[2]],0,true);
else if(o[1]=='expand')s.expand(o[2]);else if(o[1]=='contract')s.contract(o[2]);else if(o[1]=='smooth')s.smooth(o[2]);else if(o[1]=='border')s.selectBorder(o[2]);else if(o[1]=='feather')s.feather(o[2]);else s.invert()}
var ok=true;try{s.bounds}catch(e){ok=false}if(ok){var b=new SolidColor();b.rgb.hexValue='000000';s.fill(b);s.deselect()}else log+=C[i][0]+' no selection\\n';
d.saveAs(new File('%s'+'s_'+i+'_ps.png'),new PNGSaveOptions(),true)}catch(e){log+=C[i][0]+' '+e+'\\n'}app.activeDocument.close(SaveOptions.DONOTSAVECHANGES)}
app.preferences.rulerUnits=u;'done\\n'+log'''%(HERE,json.dumps(list(C.items())),F)
    if '-pc' not in sys.argv:
        open(H+'/sel.jsx','w').write(js); subprocess.run(['open','-b','com.adobe.Photoshop'])
        r=subprocess.run(['osascript','-e','with timeout of 90 seconds','-e','tell application id "com.adobe.Photoshop" to do javascript file (POSIX file "%s/sel.jsx")'%H,'-e','end timeout'],capture_output=True,text=True); print(r.stdout,r.stderr)
    p=PC()
    for i,(n,ops) in enumerate(C.items()):
        p.d_doc(200,200); err=''
        for o in ops:
            try:
                if o[0]=='rect': r=o[1]; p.ex('select.rect',dict(x=r[0],y=r[1],width=r[2]-r[0],height=r[3]-r[1],mode=o[2]))
                elif o[0]=='ell': r=o[1]; p.ex('select.rect',dict(x=r[0],y=r[1],width=r[2]-r[0],height=r[3]-r[1],mode=o[2],shape='ellipse',ellipse=True,antiAlias=True))
                elif o[0]=='poly': p.ex('select.lasso',dict(points=o[1],mode=o[2],antiAlias=True))
                elif o[1]=='inverse': p.ex('select.inverse')
                else: p.ex('select.modify.'+o[1],dict(radius=o[2]))
            except Exception as e: err+=str(e)[:100]+' '
        try: p.ex('edit.fill',dict(contents='color',color='#000000'))
        except Exception as e: err+=str(e)[:100]
        p.call('doc.save',{'path':'s_%d_pc.png'%i})
        try: a,b=[Image.open(F+'s_%d_%s.png'%(i,w)).convert('RGBA').getchannel('A') for w in('ps','pc')]
        except Exception as e: print(n,e); continue
        d=ImageChops.difference(a,b); h=d.histogram(); print('%-14s max %3d  over8 %5d  px'%(n,d.getextrema()[1],sum(h[9:])),a.getbbox(),b.getbbox(),err)
