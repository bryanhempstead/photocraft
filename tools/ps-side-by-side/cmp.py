import ps,pc,sys,json
def go(cases,verbose=False,sel=True):
    P=ps.run(cases); s=pc.PC(); bad=0
    for c,p in zip(cases,P):
        q=s.run(*c); a=p.get('state'); b=q['state']
        diffs=[]
        ka=[(r['n'],r['in_'],r['k']) for r in a['rows']]; kb=[(r['n'],r['in_'],r['k']) for r in b['rows']]
        if ka!=kb: diffs.append('TREE\n      ps %s\n      pc %s'%(' '.join(f"{n}<{i}" for n,i,_ in ka),' '.join(f"{n}<{i}" for n,i,_ in kb)))
        else:
            for x,y in zip(a['rows'],b['rows']):
                for f in ('r','vis','op','clip')+(('sel',) if sel else ()):
                    if f=='r' and x['k']=='group': continue
                    if f=='r' and max(abs(u-v) for u,v in zip(x[f],y[f]))<=0: continue
                    if x[f]!=y[f]: diffs.append(f"{x['n']}.{f} ps {x[f]} pc {y[f]}")
        if a['size']!=b['size']: diffs.append(f"size ps {a['size']} pc {b['size']}")
        if a['selb']!=b['selb']: diffs.append(f"selection ps {a['selb']} pc {b['selb']}")
        if p['err'] or q['err']: diffs.append(f"err ps {p['err']} pc {q['err']}")
        if diffs: bad+=1; print('DIFF',c[0]); [print('    ',d) for d in diffs]
        else: print('same',c[0])
        if verbose: print(json.dumps(b))
    print(f'{len(cases)-bad}/{len(cases)} same')
