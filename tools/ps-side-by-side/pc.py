import json,subprocess,os
R=os.path.abspath(os.path.dirname(os.path.abspath(__file__))+'/../../target')+'/'
def binp():
    return max([R+x for x in('debug/photocraft-cli','release/photocraft-cli') if os.path.exists(R+x)],key=os.path.getmtime)
W=os.path.realpath(R+'ps-side-by-side/fmt')
class PC:
    def __init__(s):
        env=dict(os.environ,PHOTOCRAFT_CONFIG_DIR=R+'ps-side-by-side/cfg')
        s.p=subprocess.Popen([binp(),'serve','--automation-write-root',W,'--automation-read-root',W],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,text=True,env=env); s.i=0
    def call(s,m,p={}):
        s.i+=1; s.p.stdin.write(json.dumps({'id':s.i,'method':m,'params':p})+'\n'); s.p.stdin.flush()
        while True:
            l=s.p.stdout.readline()
            if not l: raise Exception('server died')
            r=json.loads(l)
            if r.get('id')==s.i: break
        if not r.get('ok'): raise Exception(r.get('error'))
        return r.get('result')
    def ex(s,c,p={}): return s.call('engine.execute',{'command':c,'params':p})
    def ins(s): return s.ex('document.inspect')
    def flat(s):
        d=s.ins(); out=[]
        def w(ls,par):
            for l in ls:   # order fixed below
                ab=l.get('artboard'); k='board' if ab else ('group' if 'children' in l else 'layer')
                b=l.get('bounds')
                if ab: x=ab['rect']; r=[x[0],x[1],x[0]+x[2],x[1]+x[3]]
                else: r=[b[0],b[1],b[0]+b[2],b[1]+b[3]] if b else [0,0,0,0]
                out.append(dict(n=l['name'],in_=par,k=k,r=r,vis=l['visible'],op=round(l['opacity']*100),clip=l['clipped'],sel=l['selected'],id=l['id']))
                if k!='layer': w(l['children'],l['name'])
        w(d['layers'],''); return d,out
    def id(s,n):
        for r in s.flat()[1]:
            if r['n']==n: return r['id']
        raise Exception('no layer '+n)
    def run(s,name,steps):
        o=dict(name=name,err=[])
        for st in steps:
            try: getattr(s,'d_'+st[0])(*st[1:])
            except Exception as e: o['err'].append(st[0]+': '+str(e)[:200])
        d,rows=s.flat()
        for r in rows: r.pop('id')
        sb=d.get('selection') or d.get('selectionBounds')
        if isinstance(sb,dict): sb=sb.get('bounds')
        o['state']=dict(size=[d.get('width'),d.get('height')],rows=rows,selb=[sb[0],sb[1],sb[0]+sb[2],sb[1]+sb[3]] if sb else None)
        s.raw=d
        return o
    def d_doc(s,w,h): s.ex('file.new',dict(width=w,height=h,background='transparent',resolution=72)); s.first=True
    def d_board(s,n,r):
        s.ex('layer.new.artboard',dict(name=n,rect=[r[0],r[1],r[2]-r[0],r[3]-r[1]]))
        if s.first: s.first=False; s.ex('layer.delete',dict(layer=s.id('Layer 1')))
        s.d_pick([n])
    def d_rename(s,n): s.ex('layer.setProps',dict(name=n))
    def d_layer(s,n): s.ex('layer.new.layer',dict(name=n))
    def d_selrect(s,r,m='replace'): s.ex('select.rect',dict(x=r[0],y=r[1],width=r[2]-r[0],height=r[3]-r[1],mode=m))
    def d_rect(s,n,r,h): s.d_layer(n); s.d_selrect(r); s.ex('edit.fill',dict(contents='color',color='#'+h)); s.d_none()
    def d_pick(s,names):
        for i,n in enumerate(names): s.ex('layer.select',dict(layer=s.id(n),mode='add' if i else 'replace'))
    def d_move(s,x,y): s.ex('layer.translate',dict(dx=x,dy=y))
    def d_setboard(s,r): s.ex('layer.artboard.set',dict(rect=[r[0],r[1],r[2]-r[0],r[3]-r[1]]))
    def d_xf(s,o):
        import math
        rows=[r for r in s.flat()[1] if r['sel']]; b=[min(r['r'][i] for r in rows) for i in(0,1)]+[max(r['r'][i] for r in rows) for i in(2,3)]
        ax={'QCSAverage':((b[0]+b[2])/2,(b[1]+b[3])/2),'QCSCorner0':(b[0],b[1])}[o.get('at','QCSAverage')]
        a=math.radians(o.get('rot',0)); sx=o.get('w',100)/100; sy=o.get('h',100)/100; k=math.tan(math.radians(o.get('skew',0)))
        # scale, then skew, then rotate about ax
        m=[[math.cos(a),-math.sin(a)],[math.sin(a),math.cos(a)]]; q=[]
        for x,y in((b[0],b[1]),(b[2],b[1]),(b[2],b[3]),(b[0],b[3])):
            x=(x-ax[0])*sx; y=(y-ax[1])*sy; x+=k*y; q.append([ax[0]+o.get('dx',0)+m[0][0]*x+m[0][1]*y, ax[1]+o.get('dy',0)+m[1][0]*x+m[1][1]*y])
        s.ex('edit.transform',dict(rect=b,quad=q))
    def d_lock(s,w): s.ex('layer.lockLayers',{ {'protectAll':'all','protectPosition':'position','protectTransparency':'transparency','protectComposite':'pixels','protectArtboardAutonest':'artboard'}[w]:True})
    def d_vis(s,b): s.ex('layer.setProps',dict(visible=b))
    def d_op(s,v): s.ex('layer.setProps',dict(opacity=v/100))
    def d_align(s,w): s.ex('layer.align.'+{'ADSTops':'topEdges','ADSCentersV':'verticalCenters','ADSBottoms':'bottomEdges','ADSLefts':'leftEdges','ADSCentersH':'horizontalCenters','ADSRights':'rightEdges'}[w])
    def d_dist(s,w): s.ex('layer.distribute.'+{'ADSCentersV':'verticalCenters','ADSCentersH':'horizontalCenters'}[w])
    def d_arr(s,w): s.ex('layer.arrange.'+dict(forward='bringForward',backward='sendBackward',front='bringToFront',back='sendToBack')[w])
    def d_crop(s,r): s.ex('image.crop',dict(x=r[0],y=r[1],width=r[2]-r[0],height=r[3]-r[1]))
    def d_canvas(s,w,h,a): s.ex('image.canvasSize',dict(width=w,height=h,anchor={'TOPLEFT':'topLeft','MIDDLECENTER':'center','BOTTOMRIGHT':'bottomRight'}[a],extensionColor='transparent'))
    def d_imgsize(s,w,h): s.ex('image.imageSize',dict(width=w,height=h,resample='nearest'))
    def d_rotCanvas(s,a): s.ex({180:'image.imageRotation.180',90:'image.imageRotation.90cw',-90:'image.imageRotation.90ccw'}[a])
for n,c,k in [('dup','layer.duplicate',0),('jump','layer.new.layerViaCopy',0),('cut','edit.cut',0),('copy','edit.copy',0),('paste','edit.paste',0),('pasteInPlace','edit.pasteSpecial.pasteInPlace',0),('group','layer.groupLayers',0),('ungroup','layer.ungroupLayers',0),('clip','layer.createClippingMask',0),('unclip','layer.releaseClippingMask',0),('merge','layer.mergeLayers',0),('flatten','layer.flattenImage',0),('mergeVisible','layer.mergeVisible',0),('del','layer.delete',0),('clear','edit.clear',0),('smart','layer.smartObjects.convertToSmartObject',0),('all','select.all',0),('none','select.deselect',0),('inverse','select.inverse',0),('expand','select.modify.expand',1),('contract','select.modify.contract',1),('smooth','select.modify.smooth',1),('border','select.modify.border',1),('feather','select.modify.feather',1),('selAllLayers','select.allLayers',0),('trim','image.trim',0),('reveal','image.revealAll',0)]:
    setattr(PC,'d_'+n,(lambda c:(lambda s,v: s.ex(c,dict(radius=v))))(c) if k else (lambda c:(lambda s: s.ex(c)))(c))
