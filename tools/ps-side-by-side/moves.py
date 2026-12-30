import show
from boards import B
F=[['doc',1000,600],['board','A',[0,0,300,300]],['rect','r',[50,50,150,150],'ff0000'],['board','B',[500,0,800,300]],['rect','b',[520,50,570,100],'0000ff'],['layer','f0'],['del']]
free=B+[['pick',['g']],['move',0,210]]  # g free at 200,410
P=[['doc',400,400],['rect','x',[10,10,60,60],'ff0000'],['rect','y',[100,100,200,200],'00ff00'],['rect','z',[300,300,350,350],'0000ff']]
S=[(n,s) for n,s in [
('free g',free),('board grows over free g',free+[['pick',['A']],['setboard',[0,0,400,600]]]),
('board moves over free g',free+[['pick',['A']],['move',0,200]]),
('board moves off nothing',free+[['pick',['B']],['move',-450,350]]),
('board A moves leaving group',B+[['pick',['A']],['move',50,50]]),
('resize A cutting g partially',B+[['pick',['A']],['setboard',[0,0,250,250]]]),
('resize A small g center out',B+[['pick',['A']],['setboard',[0,0,210,400]]]),
('grouped child when shrunk',B+[['pick',['r','g']],['group'],['rename','G'],['pick',['A']],['setboard',[0,0,180,180]]]),
('grouped child moved out',B+[['pick',['r','g']],['group'],['rename','G'],['pick',['r']],['move',0,450]]),
('delete middle',P+[['pick',['y']],['del']]),('delete top',P+[['pick',['z']],['del']]),('delete bottom',P+[['pick',['x']],['del']]),
('delete two',P+[['pick',['x','y']],['del']]),('delete two top',P+[['pick',['z','y']],['del']]),
('delete in group',P+[['pick',['x','y']],['group'],['rename','G'],['pick',['y']],['del']]),
('delete group',P+[['pick',['x','y']],['group'],['rename','G'],['del']]),
('merge group',P+[['pick',['x','y']],['group'],['rename','G'],['merge']]),
('ungroup',P+[['pick',['x','y']],['group'],['rename','G'],['ungroup']]),
('copy paste plain',P+[['pick',['x']],['copy'],['paste']]),
('copy paste plain other active',P+[['pick',['x']],['copy'],['pick',['z']],['paste']]),
('copy two plain',P+[['pick',['x','y']],['copy'],['paste']]),
('selcopy plain',P+[['pick',['x']],['selrect',[0,0,40,40]],['copy'],['paste']]),
('selcopy desel plain',P+[['pick',['x']],['selrect',[0,0,40,40]],['copy'],['none'],['paste']]),
('selcopy other sel',P+[['pick',['x']],['selrect',[0,0,40,40]],['copy'],['selrect',[200,200,300,260]],['paste']]),
('all copy',P+[['pick',['y']],['all'],['copy'],['none'],['paste']]),
('cut paste',P+[['pick',['y']],['all'],['cut'],['none'],['paste']]),
('group selected order',P+[['pick',['x','z']],['group'],['rename','G']]),
('jump sel',P+[['pick',['y']],['selrect',[110,110,150,150]],['jump']]),
('jump group',P+[['pick',['x','y']],['group'],['rename','G'],['jump']]),
('clear',P+[['pick',['y']],['selrect',[0,0,150,150]],['clear']]),
('scale up',P+[['pick',['y']],['xf',{'w':200,'h':200}]]),('scale 150',P+[['pick',['y']],['xf',{'w':150,'h':150}]]),('scale down',P+[['pick',['y']],['xf',{'w':50,'h':50}]]),
('scale frac',P+[['pick',['y']],['xf',{'w':133,'h':133}]]),
('rot45',P+[['pick',['y']],['xf',{'rot':45}]]),('rot90',P+[['pick',['y']],['xf',{'rot':90}]]),('rot10',P+[['pick',['y']],['xf',{'rot':10}]]),('skew',P+[['pick',['y']],['xf',{'skew':20}]]),
('scale two',P+[['pick',['x','y']],['xf',{'w':200,'h':200}]]),
('smart scale',P+[['pick',['y']],['smart'],['xf',{'w':200,'h':200}]]),('smart rot',P+[['pick',['y']],['smart'],['xf',{'rot':30}]]),
]]
if __name__=='__main__':
    import cmp; cmp.go(S)
