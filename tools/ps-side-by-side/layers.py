import ps,sys
P=[['doc',400,400],['rect','a',[10,10,60,60],'ff0000'],['rect','b',[100,100,200,200],'00ff00'],['rect','c',[300,300,350,350],'0000ff'],['rect','d',[20,300,60,350],'ffff00']]
G=P+[['pick',['b','c']],['group'],['rename','G']]
S=[(n,s) for n,s in [
('clip two',P+[['pick',['b','c']],['clip']]),
('clip one',P+[['pick',['c']],['clip']]),
('unclip lower of two',P+[['pick',['b','c']],['clip'],['pick',['b']],['unclip']]),
('unclip upper of two',P+[['pick',['b','c']],['clip'],['pick',['c']],['unclip']]),
('forward two',P+[['pick',['a','b']],['arr','forward']]),
('forward two apart',P+[['pick',['a','c']],['arr','forward']]),
('front two',P+[['pick',['a','c']],['arr','front']]),
('back two',P+[['pick',['b','d']],['arr','back']]),
('backward two',P+[['pick',['c','d']],['arr','backward']]),
('forward at top',P+[['pick',['d']],['arr','forward']]),
('forward into group',G+[['pick',['a']],['arr','forward']]),
('forward out of group',G+[['pick',['c']],['arr','forward']]),
('backward out of group',G+[['pick',['b']],['arr','backward']]),
('front in group',G+[['pick',['b']],['arr','front']]),
('back in group',G+[['pick',['c']],['arr','back']]),
('forward a clipped',P+[['pick',['c']],['clip'],['arr','forward']]),
('forward a base',P+[['pick',['c']],['clip'],['pick',['b']],['arr','forward']]),
('delete base',P+[['pick',['c']],['clip'],['pick',['b']],['del']]),
('group clipped',P+[['pick',['c']],['clip'],['pick',['c']],['group']]),
('group base+clipped',P+[['pick',['c']],['clip'],['pick',['b','c']],['group']]),
('merge two mid',P+[['pick',['b','c']],['merge']]),
('merge two apart',P+[['pick',['a','c']],['merge']]),
('merge down',P+[['pick',['c']],['merge']]),
('merge visible',P+[['pick',['b']],['mergeVisible']]),
('merge visible hidden',P+[['pick',['a']],['vis',False],['pick',['b']],['mergeVisible']]),
('dup two',P+[['pick',['a','c']],['dup']]),
('dup hidden locked',P+[['pick',['a']],['op',50],['lock','protectPosition'],['dup'],['move',5,5]]),
('dup clipped',P+[['pick',['c']],['clip'],['dup']]),
('new layer above selected',P+[['pick',['b']],['layer','n']]),
('new layer in open group sel group',G+[['pick',['G']],['layer','n']]),
('new layer above clipped',P+[['pick',['c']],['clip'],['pick',['b']],['layer','n']]),
('smart two',P+[['pick',['a','c']],['smart']]),
('align tops',P+[['pick',['a','b','c']],['align','ADSTops']]),
('align centers sel',P+[['pick',['a']],['all'],['align','ADSCentersH']]),
('dist h',P+[['pick',['a','b','c','d']],['dist','ADSCentersH']]),
('flatten',P+[['flatten']]),
]]
if __name__=='__main__':
    import show,cmp
    if len(sys.argv)>1: ps.run(S)
    else: cmp.go(S)
