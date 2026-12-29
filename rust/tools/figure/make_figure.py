"""Makes the On Foot page's armour figure: crates/gc-app/assets/figure.bin

    python tools/figure/make_figure.py            (needs numpy, takes seconds)

Every shape below is this project's own, written as distance formulas and
turned into triangles with "surface nets". Nothing comes from the game's files
or from another app. Units are metres, y is up, the figure faces +z.

File layout, little endian: b"GCF1", u32 part count, f32 centre x y z, f32
scale; then per part: u32 part id, u32 vertices, u32 indices, the vertices
(i16 x y z, i16 unused, i8 normal x y z, i8 unused) and the u16 indices.
A position is centre + value / 32767 * scale. The part ids are `Part` in
crates/gc-app/src/figure3d.rs.
"""
import os, struct, sys, time
import numpy as np
# ---------- shape maths ----------
def ln(v,k=2): return (np.abs(v)**k).sum(-1)**(1/k)
def smin(a,b,k): h=np.clip(.5+.5*(b-a)/k,0,1); return b+(a-b)*h-k*h*(1-h)
def smax(a,b,k): return -smin(-a,-b,k)
def box(p,c,h,r=.01):
    q=np.abs(p-np.array(c))-(np.array(h)-r); return np.sqrt((np.maximum(q,0)**2).sum(-1))+np.minimum(q.max(-1),0)-r
def ell(p,c,r): r=np.array(r); q=(p-np.array(c))/r; k=np.sqrt((q*q).sum(-1)); return (k-1)*r.min()
def cap(p,a,b,ra,rb):
    a,b=np.array(a),np.array(b); d=b-a; t=np.clip(((p-a)@d)/(d@d),0,1); return np.sqrt(((p-a-t[:,None]*d)**2).sum(-1))-(ra+(rb-ra)*t)
def cyl(p,c,ax,r,h,e=.004):
    q=p-np.array(c); ax=np.array(ax,float); ax/=np.linalg.norm(ax); y=q@ax; x=np.sqrt(np.maximum((q*q).sum(-1)-y*y,0)); return smax(x-r,np.abs(y)-h,e)
def frame(a,b,front=(0,0,1)):
    a,b=np.array(a,float),np.array(b,float); y=b-a; L=np.linalg.norm(y); y/=L; z=np.array(front,float); z-=y*(z@y); z/=np.linalg.norm(z); return a,np.stack([np.cross(y,z),y,z]),L
def loc(p,F): return (p-F[0])@F[1].T
def groove(d,s,w=.0035,dep=.006): return d+dep*np.clip(1.6-np.abs(s)/w,0,1)
def plate(q,L,t0,t1,r0,r1,k=3.2,e=.006,off=(0,0),bul=.0):
    """tapered boxy tube along y, r=(rx,rz)"""
    t=np.clip((q[:,1]/L-t0)/(t1-t0),0,1); m=1+bul*np.sin(np.pi*t); rx=(r0[0]+(r1[0]-r0[0])*t)*m; rz=(r0[1]+(r1[1]-r0[1])*t)*m
    s=((np.abs((q[:,0]-off[0])/rx))**k+(np.abs((q[:,2]-off[1])/rz))**k)**(1/k)
    return smax((s-1)*np.minimum(rx,rz), np.abs(q[:,1]-L*(t0+t1)/2)-L*(t1-t0)/2, e)
SH,EL,WR,HA=(.205,1.475,-.01),(.335,1.21,-.02),(.435,.985,.05),(.475,.895,.075)
HI,KN,AN=(.105,.93,0),(.14,.515,.015),(.165,.105,-.02)
UA,FA,TH,SN=frame(SH,EL),frame(EL,WR),frame(HI,KN),frame(KN,AN)
# ---------- the figure, one function per armour slot ----------
def undersuit(p):
    q=p.copy(); q[:,0]=np.abs(q[:,0])
    d=smin(ell(q,(0,1.33,0),(.15,.21,.09)),ell(q,(0,1.05,0),(.118,.17,.082)),.07)
    d=smin(d,cap(q,(0,1.5,0),(0,1.62,.0),.068,.064),.04)
    for a,b,r,s in ((SH,EL,.058,.046),(EL,WR,.046,.034),(HI,KN,.076,.058),(KN,AN,.058,.042)): d=smin(d,cap(q,a,b,r,s),.03)
    rib=np.sin(p[:,1]*2*np.pi/.017); return d+.0016*np.clip(rib*2,-1,1)
def hand(p):
    F=frame(WR,HA); q=loc(p,F)*np.array([-1,1,1]); d=smin(box(q,(0,.045,0),(.021,.048,.042),.016),cap(q,(0,0,0),(0,.02,0),.034,.034),.02)
    for i,z in enumerate((-.031,-.0105,.0105,.031)):
        l=.066-.008*abs(i-1.6); d=smin(d,cap(q,(0,.088,z),(-.012,.088+l*.55,z*1.05),.0115,.0105),.006); d=np.minimum(d,cap(q,(-.012,.088+l*.55,z*1.05),(-.032,.088+l,z),.0105,.009))
    d=smin(d,cap(q,(-.004,.03,.04),(-.022,.085,.068),.0135,.010),.012)
    return np.minimum(d,box(q,(.021,.048,0),(.008,.03,.034),.005))
def helmet(p):
    x=np.abs(p[:,0]); d=ell(p,(0,1.735,-.008),(.112,.132,.136)); jaw=box(p,(0,1.655,.045),(.066,.05,.082),.03); d=smin(d,jaw,.045)
    d=smax(d,-(p[:,1]-1.602),.01)
    v=smax(ell(p,(0,1.728,.03),(.099,.072,.128)),-(p[:,2]-.028),.004); d=smax(d,-(v-.006),.005)
    d=smin(d,smax(ell(p,(0,1.745,-.012),(.116,.14,.142)),x-.017,.003),.003)          # crest
    d=np.minimum(d,cyl(np.c_[x,p[:,1],p[:,2]],(.108,1.715,-.012),(1,0,0),.036,.013)); d=smax(d,-cyl(np.c_[x,p[:,1],p[:,2]],(.124,1.715,-.012),(1,0,0),.021,.007),.002)
    d=np.minimum(d,cap(np.c_[x,p[:,1],p[:,2]],(.05,1.64,.118),(.082,1.665,.07),.015,.015))           # breather
    d=groove(d,p[:,1]-1.79-.35*(p[:,2]+.02),.003,.005); d=np.where(p[:,2]<.02,groove(d,p[:,2]+.052,.003,.005),d)
    for i in range(3): d=np.where((x<.03)&(p[:,2]>.1),groove(d,p[:,1]-1.625-.013*i,.003,.006),d)
    return d
def visor(p): 
    d=ell(p,(0,1.728,.03),(.095,.068,.124)); return smax(d,-(p[:,2]-.035),.004)
def torso(p):
    x=np.abs(p[:,0]); q=np.c_[x,p[:,1],p[:,2]]
    t=np.clip((p[:,1]-1.17)/.33,0,1); rx=.15+.05*t-.05*np.clip((t-.8)/.2,0,1); rz=.118+.022*np.sin(t*2.6)
    s=((x/rx)**2.9+(np.abs(p[:,2]-.004)/rz)**2.6)**(1/2.75); d=smax((s-1)*.12,np.abs(p[:,1]-1.345)-.175,.012)
    d=smax(d,-cap(q,(.215,1.47,-.01),(.4,1.46,-.01),.078,.1),.008)
    pec=smax(box(q,(.075,1.405,.1),(.062,.066,.05),.014),-(x-.011),.003); d=smin(d,pec,.004)
    d=smin(d,box(p,(0,1.262,.108),(.052,.052,.026),.008),.004); d=np.minimum(d,box(p,(0,1.262,.133),(.03,.03,.006),.003)); d=groove(d,p[:,1]-1.318+.25*x,.0035,.007)
    ring=smax(np.sqrt((np.sqrt(p[:,0]**2+(p[:,2]-.0)**2)-.098)**2+0*x)-.02,np.abs(p[:,1]-1.535-.12*(-p[:,2]))-.03,.008); d=np.minimum(d,ring)
    d=np.where(p[:,2]>0,groove(d,x-.137+.2*(p[:,1]-1.4),.003,.006),d)
    d=np.minimum(d,box(q,(.115,1.262,.093),(.03,.036,.022),.006)); d=np.where(x>.09,groove(d,p[:,1]-1.274,.0025,.004),d)
    for i in range(3):                                                             # belly plates
        y=1.142-.047*i; b=smax((((x/(.146+.004*i))**2.8+(np.abs(p[:,2])/(.118))**2.6)**(1/2.7)-1)*.11,np.abs(p[:,1]-y+.12*x)-.0195,.006); d=np.minimum(d,b)
    return d
def belt(p):
    x=np.abs(p[:,0]); q=np.c_[x,p[:,1],p[:,2]]; r=((x/.176)**2.6+(np.abs(p[:,2])/.126)**2.6)**(1/2.6)
    d=smax((r-1)*.12,np.abs(p[:,1]-.985)-.024,.005)
    for c,h in (((.07,.965,.124),(.026,.036,.02)),((.142,.96,.086),(.026,.036,.024)),((.178,.955,-.01),(.02,.045,.034)),((.09,.96,-.12),(.036,.036,.022))): d=np.minimum(d,groove(box(q,c,h,.007),p[:,1]-c[1]-.012,.0025,.004))
    d=np.minimum(d,box(p,(0,.985,.127),(.028,.021,.012),.004))
    f=smax(box(p,(0,.9,.075),(.055+0*0,.075,.036),.012),(p[:,1]-.93)*-.35+x-.05,.006); return np.minimum(d,f)
def upperarm(p0):
    q=loc(p0,UA); L=UA[2]; c=np.array(SH)+[.018,.004,0]; p=(p0-c)*np.array([1.06,1.28,1.02])+c
    a=ell(p,c,(.094,.1,.104)); a=smax(a,(p-c)@np.array([.28,.96,0])-.082,.006); a=smax(a,(p-c)@np.array([.97,.24,0])-.08,.006); a=smax(a,-(ell(p,c,(.08,.086,.09))),.004); n=np.array([.62,-.55,0]); 
    o=np.array([.80,.6,0]); a=smax(a,-((p-c)@o)-.012,.005); a=groove(a,(p-c)@o-.034,.003,.006)
    lip=smax(np.abs(ell(p,c,(.1,.106,.11)))-.006,np.abs((p-c)@o+.004)-.011,.003); d=np.minimum(a,lip)
    low=smax(np.abs(ell(p,c-np.array([-.014,.034,0]),(.09,.098,.098)))-.006,np.abs((p-c)@o+.034)-.024,.004); d=np.minimum(d,low)
    d=np.minimum(d,box((p-c)@frame((0,0,0),o)[1].T,(0,.098,0),(.026,.007,.04),.004)); d*=.8
    b=plate(q,L,.5,.86,(.062,.064),(.054,.056)); b=groove(b,q[:,1]-L*.68,.003,.005); return np.minimum(d,b)
def forearm(p):
    q=loc(p,FA); L=FA[2]; d=plate(q,L,.13,.93,(.058,.062),(.043,.048),3.4,.008,bul=.1); d=groove(d,q[:,1]-L*.34,.003,.006); d=groove(d,q[:,1]-L*.8,.003,.006)
    d=np.minimum(d,groove(box(q,(-.0,L*.56,.058),(.026,.052,.012),.005),q[:,1]-L*.56,.0025,.003)); d=np.minimum(d,box(q,(-.052,L*.53,0),(.012,.06,.026),.005))
    e=cyl(p,np.array(EL)+[0,0,-.03],(0,0,1),.043,.026,.008); e=smax(e,-cyl(p,np.array(EL)+[0,0,-.06],(0,0,1),.024,.008),.003); return np.minimum(d,smin(e,box(p,np.array(EL)+[.0,0,-.02],(.05,.04,.03),.014),.01))
def thigh(p):
    q=loc(p,TH); L=TH[2]; d=plate(q,L,.17,.86,(.1,.104),(.077,.083),3.0,.01,bul=.05); d=smax(d,-(box(q,(.12,L*.2,0),(.075,.12,.2),.03)),.01)
    d=groove(d,q[:,1]-L*.36-.2*np.abs(q[:,0]),.0035,.007); d=groove(d,q[:,1]-L*.7,.003,.006); d=np.minimum(d,box(q,(0,L*.53,.088),(.04,.055,.016),.008))
    return np.minimum(d,groove(box(q,(-.093,L*.46,.0),(.022,.07,.045),.008),q[:,1]-L*.4,.0025,.004))
def shin(p):
    q=loc(p,SN); L=SN[2]; d=plate(q,L,.12,.9,(.07,.076),(.052,.058),3.0,.01,off=(0,-.004),bul=.1)
    r=smax(box(q,(0,L*.5,.066),(.024,L*.31,.024),.008),0*q[:,0]-1,.01); d=smin(d,r,.006); d=groove(d,q[:,1]-L*.32,.003,.006); d=groove(d,q[:,1]-L*.74-.25*np.abs(q[:,0]),.003,.006)
    d=np.minimum(d,box(q,(0,L*.42,-.07),(.034,.075,.02),.01))
    k=np.array(KN); kn=smin(ell(p,k+[0,.005,.035],(.062,.076,.056)),box(p,k+[0,0,.075],(.036,.046,.018),.012),.012); kn=groove(kn,p[:,1]-k[1]-.035,.003,.005); return np.minimum(d,kn)
def boot(p):
    c=np.array(AN); x=p[:,0]-c[0]; z=p[:,2]; hw=.05+.012*np.clip((z)/.12,0,1)-.03*np.clip((z-.1)/.1,0,1)
    top=.115-.62*np.clip(z-.0,0,.2)*np.clip((z)/.08,0,1)**.6
    b=smax(smax(np.abs(x)-hw,np.abs(z-.045)-.135,.03),smax(p[:,1]-top,-(p[:,1]-.022),.012),.014)
    sole=smax(smax(np.abs(x)-hw-.007,np.abs(z-.045)-.143,.03),np.abs(p[:,1]-.0135)-.0125,.004); sole=np.where(p[:,1]<.012,groove(sole,((z+.2)%.026)-.013,.004,.007),sole)
    cuff=plate(np.c_[x,p[:,1],z-c[2]],1,.085,.165,(.062,.068),(.058,.064),3,.008); d=np.minimum(smin(b,cuff,.012),sole); d=np.minimum(d,box(np.c_[x,p[:,1],z],(0,.05,.155),(.04,.026,.026),.014)); return groove(d,z-.075-.3*(p[:,1]-.05),.003,.005)
def backpack(p):
    x=np.abs(p[:,0]); q=np.c_[x,p[:,1],p[:,2]]; d=box(p,(0,1.345,-.178),(.118,.165,.062),.022); d=smin(d,box(p,(0,1.4,-.235),(.075,.075,.024),.01),.003)
    d=np.minimum(d,cap(q,(.138,1.22,-.185),(.138,1.45,-.185),.031,.031)); 
    for y in (1.255,1.415): d=np.minimum(d,smax(np.abs(np.hypot(x-.138,p[:,2]+.185)-.031)-.006,np.abs(p[:,1]-y)-.009,.002))
    d=np.minimum(d,cyl(q,(.138,1.492,-.185),(0,1,0),.014,.018)); d=groove(d,p[:,1]-1.29,.0035,.007); d=np.where(p[:,2]<-.2,groove(d,x-.05,.003,.005),d)
    for i in range(4): d=np.where((x<.045)&(p[:,2]<-.24),groove(d,p[:,1]-1.36-.024*i,.005,.012),d)
    return np.minimum(d,box(p,(0,1.215,-.243),(.05,.028,.012),.006))
def rifle(p):   # own design, hung on the back, right side
    F=frame((-.17,1.62,-.265),(.13,.98,-.265),(0,0,-1)); q=loc(p,F); L=F[2]; d=box(q,(0,.3,0),(.026,.13,.02),.007)
    d=np.minimum(d,box(q,(-.004,.15,0),(.015,.09,.013),.005)); d=np.minimum(d,cyl(q,(-.004,.04,0),(0,1,0),.0095,.09)); d=np.minimum(d,cyl(q,(-.004,-.03,0),(0,1,0),.015,.028)); d=np.minimum(d,box(q,(-.004,.51,0),(.024,.075,.014),.007)); d=np.minimum(d,box(q,(.05,.29,0),(.035,.021,.012),.005))
    d=np.minimum(d,box(q,(.045,.4,0),(.034,.014,.011),.006)); d=np.minimum(d,cyl(q,(-.044,.27,0),(0,1,0),.016,.055)); d=np.minimum(d,box(q,(-.03,.27,0),(.012,.02,.008),.003)); return groove(groove(d,q[:,1]-.25,.0025,.004),q[:,1]-.36,.0025,.004)
# ---------- surface nets ----------
def mesh(f,lo,hi,h):
    lo=np.array(lo,float); n=np.ceil((np.array(hi)-lo)/h).astype(int)+1; ax=[lo[i]+h*np.arange(n[i]) for i in range(3)]
    G=np.stack(np.meshgrid(*ax,indexing='ij'),-1).reshape(-1,3); V=np.concatenate([f(G[i:i+400000]) for i in range(0,len(G),400000)]).reshape(n); S=V<0
    c=np.zeros(n-1,int); P=np.zeros((*(n-1),3)); W=np.zeros(n-1); s=lambda a,o:a[tuple(slice(o[i],n[i]-1+o[i]) for i in range(3))]
    for a in range(3):
        for u in (0,1):
            for v in (0,1):
                o=[0,0,0]; b=[i for i in range(3) if i!=a]; o[b[0]],o[b[1]]=u,v; e=o.copy(); e[a]=1
                A,B=s(V,o),s(V,e); m=(A<0)!=(B<0); t=np.where(m,A/np.where(m,A-B,1),0); q=[u if i==b[0] else v if i==b[1] else 0 for i in range(3)]
                for i in range(3): P[...,i]+=m*(t if i==a else q[i])
                W+=m
    act=W>0; idx=-np.ones(n-1,int); idx[act]=np.arange(act.sum()); g=np.argwhere(act); X=lo+h*(g+P[act]/W[act][:,None]); T=[]
    for a in range(3):
        b,cx=(a+1)%3,(a+2)%3; sl=[slice(1,n[i]-1) for i in range(3)]; sl[a]=slice(0,n[a]-1); A=S[tuple(sl)]; sh=sl.copy(); sh[a]=slice(1,n[a]); B=S[tuple(sh)]
        for m,fl in ((A&~B,0),(~A&B,1)):
            w=np.argwhere(m); 
            if not len(w): continue
            w=w+np.array([sl[i].start for i in range(3)]); k=[]
            for du,dv in ((0,0),(1,0),(1,1),(0,1)): z=w.copy(); z[:,b]-=du; z[:,cx]-=dv; k.append(idx[z[:,0],z[:,1],z[:,2]])
            k=np.stack(k,1); k=k[:,::-1] if fl else k; T+= [k[:,[0,1,2]],k[:,[0,2,3]]]
    e=h*.35
    def gr(X): g=np.stack([f(X+e*np.eye(3)[i])-f(X-e*np.eye(3)[i]) for i in range(3)],-1)/(2*e); return g
    for _ in range(3): g=gr(X); X=X-np.clip(f(X)/np.maximum((g*g).sum(-1),.05),-h*.4,h*.4)[:,None]*g*.8
    g=gr(X); return X,g/np.maximum(np.linalg.norm(g,axis=1),1e-6)[:,None],np.concatenate(T)
def mirror(m): X,N,T=m; f=np.array([-1,1,1]); return X*f,N*f,T[:,::-1]

# ---------- parts added for the On Foot page ----------
def head(p):
    x=np.abs(p[:,0]); q=np.c_[x,p[:,1],p[:,2]]
    d=ell(p,(0,1.755,-.012),(.078,.098,.098)); d=smin(d,box(p,(0,1.683,.03),(.045,.04,.045),.03),.04)
    d=smin(d,cap(p,(0,1.52,-.01),(0,1.68,-.012),.06,.054),.03)
    d=smin(d,cap(p,(0,1.755,.084),(0,1.722,.103),.007,.012),.014)                     # nose
    d=smin(d,ell(q,(.028,1.772,.066),(.026,.011,.022)),.02)                      # brow
    d=smax(d,-ell(q,(.031,1.752,.098),(.019,.011,.018)),.01)                         # eye sockets
    d=smin(d,box(p,(0,1.695,.082),(.022,.005,.006),.004),.008)                       # mouth
    return smin(d,ell(q,(.079,1.745,-.012),(.009,.03,.018)),.006)                    # ears
def rifle2(p): return rifle(p*np.array([-1,1,1]))
def sidearm(p):   # in a holster on the right thigh
    F=frame((-.225,.86,.0),(-.235,.66,.012),(-1,0,0)); q=loc(p,F)
    d=box(q,(0,.09,0),(.03,.075,.02),.008); d=np.minimum(d,box(q,(0,.0,0),(.017,.04,.012),.006)); d=np.minimum(d,box(q,(.026,-.02,0),(.03,.014,.012),.005))
    return groove(groove(d,q[:,1]-.05,.0025,.004),q[:,1]-.13,.0025,.004)
def tool(p):      # on the left hip
    F=frame((.225,.88,-.01),(.232,.72,-.004),(1,0,0)); q=loc(p,F)
    d=box(q,(0,.06,0),(.026,.05,.019),.008); d=np.minimum(d,cyl(q,(0,.13,0),(0,1,0),.015,.032)); d=np.minimum(d,box(q,(.02,.03,0),(.022,.014,.012),.005))
    return groove(d,q[:,1]-.075,.0025,.004)
# name, function, low corner, high corner, grid step, part id, also mirrored
JOBS=[(undersuit,(-.52,.05,-.16),(.52,1.7,.16),.0052,0,0),(hand,(.36,.74,-.03),(.58,1.02,.17),.0024,0,1),
      (helmet,(-.14,1.58,-.17),(.14,1.9,.16),.0026,1,0),(visor,(-.12,1.64,0),(.12,1.81,.17),.0026,2,0),
      (torso,(-.24,1.0,-.17),(.24,1.6,.18),.0034,3,0),(belt,(-.2,.8,-.16),(.2,1.03,.16),.003,3,0),
      (upperarm,(.1,1.2,-.14),(.42,1.63,.13),.0028,4,1),(forearm,(.26,.93,-.13),(.53,1.3,.15),.0027,4,1),
      (thigh,(-.03,.5,-.14),(.28,.92,.14),.0031,5,1),(shin,(.05,.08,-.13),(.26,.63,.14),.0031,5,1),
      (boot,(.08,-.01,-.13),(.26,.19,.22),.0026,5,1),(backpack,(-.2,1.15,-.28),(.2,1.54,-.09),.003,6,0),
      (rifle,(-.25,.88,-.3),(.24,1.75,-.22),.0026,7,0),(rifle2,(-.24,.88,-.3),(.25,1.75,-.22),.0026,8,0),
      (sidearm,(-.29,.62,-.08),(-.18,.93,.09),.0022,9,0),(tool,(.18,.68,-.07),(.29,.92,.07),.0022,10,0),
      (head,(-.1,1.5,-.12),(.1,1.87,.12),.0024,11,0)]
def main():
    # The grid step is multiplied by this: larger is coarser and smaller.
    quality=float(sys.argv[1]) if len(sys.argv)>1 else 1.7
    t=time.time(); parts={}
    for f,lo,hi,h,i,m in JOBS:
        r=mesh(f,lo,hi,h*quality); parts.setdefault(i,[]).append(r)
        if m: parts[i].append(mirror(r))
    allx=np.concatenate([x for ms in parts.values() for x,_,_ in ms])
    c=(allx.max(0)+allx.min(0))/2; s=float(np.abs(allx-c).max())
    out=[b'GCF1',struct.pack('<I4f',len(parts),*c,s)]; tris=0
    for i,ms in sorted(parts.items()):
        o=np.cumsum([0]+[len(x) for x,_,_ in ms]); X=np.concatenate([m[0] for m in ms]); N=np.concatenate([m[1] for m in ms]); T=np.concatenate([m[2]+k for m,k in zip(ms,o)])
        assert len(X)<65536,(i,len(X))
        V=np.zeros(len(X),dtype=[('p','<i2',3),('u','<i2'),('n','i1',4)]); V['p']=np.round((X-c)/s*32767); V['n'][:,:3]=np.round(N*127)
        out+=[struct.pack('<3I',i,len(X),T.size),V.tobytes(),T.astype('<u2').tobytes()]; tris+=len(T)
    path=os.path.join(os.path.dirname(os.path.abspath(__file__)),'..','..','crates','gc-app','assets','figure.bin')
    data=b''.join(out); open(path,'wb').write(data)
    print(f'{tris} triangles, {len(data)/1e6:.1f} MB, {time.time()-t:.0f} s')
if __name__=='__main__': main()
