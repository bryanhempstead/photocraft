import ps,pc
def show(cases):
    P=ps.run(cases); s=pc.PC()
    for c,p in zip(cases,P):
        q=s.run(*c); print('##',c[0],p['err'],q['err'])
        for t,o in(('ps',p.get('state')),('pc',q['state'])):
            print('  ',t,o['size'],o['selb'],' | '.join(f"{'*' if r['sel'] else ''}{'^' if r['clip'] else ''}{r['n']}<{r['in_']}:{r['k'][0]}{[round(v) for v in r['r']]}{'' if r['vis'] else ' hid'}{'' if r['op']==100 else r['op']}" for r in o['rows']))
