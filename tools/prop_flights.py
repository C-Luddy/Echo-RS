"""Every flight of a lobby object that a native server flew itself, from a decoded recording:

    python tools/prop_flights.py <msgs.csv> <out.txt> <0 stock lobby, 1 christmas>

For `replay_flights` (src/engine/props.rs), which flies them again with this server's physics.
"""
import sys,math
F,out,x=sys.argv[1:4]
f=lambda r,a,n:(r>>a)&((1<<n)-1)
cur={};done=[];last={}
def close(k):
    s=cur.pop(k,None)
    if s and len(s)>40: done.append((k,s))
for l in open(F):
    if l[:3]!='s2c' or 'PhysicsSim' not in l[:110]: continue
    a=l.split(',',8)
    if len(a)<9: continue
    h=a[7]
    if h[:8]!='ffffffff' or h[8:16] not in('045cc7b1','b7443dd3','26452bfc'): continue
    st=int.from_bytes(bytes.fromhex(h[16:32]),'little')/1e6
    s=h[8:16]
    if last.get(s,-1)>=st: continue
    last[s]=st
    d=bytes.fromhex(h);v=int.from_bytes(d,'little');n=int.from_bytes(d[16:20],'little')//80;here=set()
    for i in range(min(n,(len(d)*8-192)//284)):
        r=(v>>(192+284*i))&((1<<284)-1);k=(s,f(r,11,7));here.add(k)
        p=[f(r,75+19*j,19)/1000-250 for j in range(3)];w=[(f(r,164+12*j,12)-1536)/32 for j in range(3)];sp=math.hypot(*w)
        c=cur.get(k);key=(f(r,0,4),f(r,4,4))
        if c:
            pt,pr,pp,pk,ps=c[-1]
            if pk!=key or st-pt>.3 or sp>ps+.25 or math.dist(p,pp)>sp*(st-pt)*3+.3: close(k);c=None
        if c is None and (sp>.05): c=cur[k]=[]
        if c is not None: c.append((st,r,p,key,sp))
    for k in list(cur):
        if k[0]==s and k not in here: close(k)
for k in list(cur): close(k)
with open(out,'w') as o:
    for k,s in done:
        if sum(math.dist(a[2],b[2]) for a,b in zip(s,s[1:]))<.1: continue
        o.write(f'S {x} {k[0]} {k[1]}\n')
        t0=s[0][0];nx=0
        for q in s:
            if q[0]-t0>=nx: o.write(f'{q[0]-t0:.4f} {q[1].to_bytes(36,"little").hex()}\n');nx+=.25
print(F[-50:],len(done))
