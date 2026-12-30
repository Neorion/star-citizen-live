"""Makes the On Foot page's armour figure: crates/gc-app/assets/figure.bin

    python tools/figure/make_figure.py            (needs numpy, takes seconds)

Every shape below is this project's own, written as distance formulas and
turned into triangles with "surface nets". Nothing comes from the game's files
or from another app. Units are metres, y is up, the figure faces +z.

File layout, little endian: b"GCF1", u32 mesh count, f32 centre x y z, f32
scale; then per mesh: u32 part id (a part can have several), u32 vertices, u32 indices, the vertices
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
SH,EL,WR,HA=(.192,1.468,-.012),(.292,1.205,-.035),(.338,.975,.04),(.356,.885,.07)
HI,KN,AN=(.095,.93,0),(.122,.515,.02),(.146,.105,-.018)
UA,FA,TH,SN=frame(SH,EL),frame(EL,WR),frame(HI,KN),frame(KN,AN)
def facet(d,q,r,ax=(0,2),k=.7071,e=.003):
    """cuts the two front corners of a limb plate flat, r from its middle"""
    return smax(d,(np.abs(q[:,ax[0]])*k+q[:,ax[1]]*k)-r,e)
def step(d,y,at,by=.004,e=.0015):
    """a lower rim: everything past `at` sits `by` further in"""
    return d+by*np.clip((y-at)/e,0,1)
# ---------- the figure, one function per armour slot ----------
def undersuit(p):
    q=p.copy(); q[:,0]=np.abs(q[:,0])
    d=smin(ell(q,(0,1.34,0),(.158,.2,.092)),ell(q,(0,1.05,0),(.122,.16,.088)),.07)
    d=smin(d,ell(q,(.075,1.4,.045),(.07,.06,.045)),.03)
    d=smin(d,cap(q,(0,1.48,-.01),(0,1.62,.0),.066,.06),.04)
    for a,b,r,s in ((SH,EL,.054,.042),(EL,WR,.043,.031),(HI,KN,.078,.052),(KN,AN,.050,.038)): d=smin(d,cap(q,a,b,r,s),.03)
    d=smin(d,ell(loc(q,SN),(0,.12,-.022),(.043,.1,.045)),.02)                      # calf
    d=smin(d,ell(loc(q,FA),(0,.07,0),(.044,.075,.046)),.02)
    return d
def hand(p):
    F=frame(WR,HA); q=loc(p,F)*np.array([-1,1,1]); d=smin(box(q,(0,.045,0),(.019,.046,.040),.015),cap(q,(0,-.01,0),(0,.02,0),.031,.031),.02)
    for i,z in enumerate((-.030,-.010,.010,.030)):
        l=.066-.008*abs(i-1.6); d=smin(d,cap(q,(0,.088,z),(-.014,.088+l*.55,z*1.04),.0108,.0098),.005); d=np.minimum(d,cap(q,(-.014,.088+l*.55,z*1.04),(-.036,.088+l*.95,z),.0098,.0082))
    d=smin(d,cap(q,(-.004,.03,.038),(-.026,.085,.062),.0128,.0095),.012)
    return np.minimum(d,smax(box(q,(.019,.045,0),(.007,.03,.031),.004),np.abs(q[:,2])*.6+q[:,1]-.083,.003))
def helmet(p):
    x=np.abs(p[:,0]); q=np.c_[x,p[:,1],p[:,2]]
    d=ell(p,(0,1.742,-.012),(.107,.126,.134))
    d=smin(d,box(p,(0,1.662,.028),(.062,.052,.082),.026),.05)                        # jaw
    d=smax(d,x*.80+p[:,2]*.60-.122,.012); d=smax(d,x*.88+(1.70-p[:,1])*.47-.092,.012)   # flat cheeks
    d=smax(d,(1.66-p[:,1])*.72+p[:,2]*.69-.112,.010); d=smax(d,1.600-p[:,1],.008)        # chin and rim
    v=smax(smax(ell(p,(0,1.735,.0),(.112,.052,.150)),-(p[:,2]-.012-.35*x),.004),np.abs(p[:,1]-1.737)-.043+.10*x,.006)
    d=smin(d,smax(d-.006,smax(v-.013,-(v-.001),.002),.003),.002); d=smax(d,-(v-.002),.003)   # visor frame
    d=np.minimum(d,smax(ell(p,(0,1.742,-.012),(.112,.133,.141)),smax(x-.022,1.80-p[:,1]-.6*np.maximum(-p[:,2]-.02,0),.003),.003))  # crest
    d=np.minimum(d,smax(cyl(q,(.100,1.715,-.030),(1,0,0),.031,.013),-(cyl(q,(.115,1.715,-.030),(1,0,0),.018,.006)),.002))
    d=np.minimum(d,box(q,(.103,1.755,-.045),(.008,.038,.012),.004))
    for i in range(3): d=np.where((x<.036-.006*i)&(p[:,2]>.06),groove(d,p[:,1]-1.668+.012*i,.0028,.005),d)
    d=np.where(p[:,2]<.0,groove(d,p[:,2]+.055,.0028,.005),d); return np.where(p[:,2]<-.05,groove(d,p[:,1]-1.70,.0028,.005),d)
def visor(p):
    x=np.abs(p[:,0]); d=smax(ell(p,(0,1.735,.0),(.104,.050,.139)),-(p[:,2]-.018-.35*x),.004); d=smax(d,x*.80+p[:,2]*.60-.124,.02)
    return smax(d,np.abs(p[:,1]-1.737)-.041+.10*x,.006)
def torso(p):
    x=np.abs(p[:,0]); q=np.c_[x,p[:,1],p[:,2]]; y=p[:,1]; z=p[:,2]
    t=np.clip((y-1.19)/.30,0,1); rx=.128+.062*np.sin(t*1.9)**1.2; rz=.104+.024*np.sin(t*2.4)
    s=((x/rx)**2.7+(np.abs(z-.002)/rz)**2.4)**(1/2.55); d=smax((s-1)*.115,np.abs(y-1.345)-.158,.010)
    d=smax(d,-cap(q,(.200,1.475,-.01),(.4,1.44,-.02),.070,.10),.006)                    # arm holes
    d=smax(d,(y-1.44)*.80+x*.42-.115,.008)                                         # sloped shoulders
    d=step(d,1.40-y-.42*x,.078,.007)                                               # chest over ribs
    pec=smax(smax(box(q,(.076,1.402,.098),(.062,.052,.044),.007),x*.55+(1.402-y)*.83-.066,.003),smax(-(x-.009),z*.82+(y-1.40)*.57-.128,.003),.002); d=smin(d,pec,.003)
    d=np.minimum(d,smax(box(p,(0,1.375,.128),(.017,.060,.012),.004),(1.36-y)*.8+x-.046,.002))    # breast bone
    d=np.minimum(d,smax(box(p,(0,1.248,.106),(.044,.036,.020),.006),x*.8+(1.248-y)*.6-.044,.002))
    ring=smax(np.abs(np.sqrt(p[:,0]**2+(z+.004)**2)-.090+.12*(y-1.53))-.011,np.abs(y-1.538+.16*z)-.036,.005); d=np.minimum(d,ring)   # collar
    st=smax(box(q,(.113,1.44,.0),(.017,.09,.128),.006),np.abs(d)-.009,.003); d=np.minimum(d,st)      # straps
    d=np.where((z>0)&(x>.06),groove(d,x-.140+.30*(y-1.34),.0028,.005),d)
    for i in range(4): d=np.where((x>.075)&(x<.118)&(z>0)&(y<1.30),groove(d,y-1.262+.011*i-.25*(x-.09),.0026,.005),d)
    for i in range(3):                                                             # belly plates, each tucked under the last
        c=1.160-.044*i; r=.125+.004*i-.10*np.abs(y-c-.022)
        b=smax((((x/r)**2.5+(np.abs(z)/(r*.80))**2.4)**(1/2.45)-1)*.10,np.abs(y-c+.16*x-.012)-.021,.004); b=smax(b,-(z+.02),.004); d=np.minimum(d,b)
    return d
def belt(p):
    x=np.abs(p[:,0]); y=p[:,1]; q=np.c_[x,y,p[:,2]]; r=((x/.150)**2.5+(np.abs(p[:,2])/.112)**2.5)**(1/2.5)
    d=smax((r-1)*.12,np.abs(y-.992)-.020,.004)
    for c,h in (((.074,.966,.104),(.024,.031,.016)),((.128,.962,.066),(.021,.031,.022)),((.150,.950,-.018),(.015,.042,.030)),((.080,.962,-.108),(.034,.030,.018))): d=np.minimum(d,groove(smax(box(q,c,h,.005),(c[1]-y)-h[1]+.10*np.abs(q[:,0]-c[0]),.003),y-c[1]-.010,.0022,.004))
    d=np.minimum(d,smax(box(p,(0,.992,.112),(.026,.019,.010),.003),x+np.abs(y-.992)-.036,.002))
    f=smax(box(p,(0,.905,.070),(.050,.070,.026),.008),(y-.95)*-.55+x-.050,.004); f=step(f,.90-y,0,.004); return np.minimum(d,f)
def upperarm(p):
    q=loc(p,UA); L=UA[2]; out=-q[:,0]; x,y,z=q.T
    s=ell(q,(-.004,.022,0),(.074,.094,.078)); s=smax(s,y-.070-.30*out,.004); s=smax(s,-out-.012,.004)       # shoulder cap
    s=smax(s,out*.72+np.abs(z)*.69-.064,.003); s=smax(s,out*.80-y*.60-.052,.003); s=smax(s,out-.062,.003)
    s=step(s,y,.034+.0,.006); s=np.where(out>.0,groove(s,np.abs(z)-.036,.0026,.004),s)
    lame=smax(smax(ell(q,(-.006,.045,0),(.070,.090,.076)),y-.118-.25*out,.003),smax(.070-y,-out-.0,.003),.003); d=np.minimum(s,lame)   # plate below it
    b=plate(q,L,.50,.88,(.052,.054),(.046,.048),2.8,.005); b=smax(b,out*.7071+z*.7071-.058,.003); b=smax(b,-out-.022,.004); b=step(b,y,L*.74,.004); b=np.where(out>.02,groove(b,z-.012,.0026,.004),b)
    return np.minimum(d,b)
def forearm(p):
    q=loc(p,FA); L=FA[2]; x,y,z=q.T; out=-x
    d=plate(q,L,.16,.94,(.053,.057),(.038,.042),2.8,.006,bul=.07); d=facet(d,np.c_[out-.0,y,z],.0615-.055*np.clip(y/L-.3,0,1)*.45)
    d=smax(d,-(out*.6+z*.8)-.030,.004); d=step(d,y,L*.78,.004); d=step(d,-y,-L*.27,.004)                    # open at the inside
    d=np.minimum(d,smax(box(q,(-.034,L*.50,.034),(.024,.052,.024),.004),(out*.7071+z*.7071)-.066,.002))
    g=smax(box(q,(-.020,L*.50,.050),(.020,.034,.010),.003),-(box(q,(-.020,L*.50,.061),(.014,.026,.004),.001)),.001); d=np.minimum(d,g)   # wrist screen
    e=smax(ell(q,(.004,.0,-.026),(.040,.052,.034)),z+.012,.004); return np.minimum(d,groove(e,y,.0026,.004))      # elbow
def thigh(p):
    q=loc(p,TH); L=TH[2]; x,y,z=q.T; out=-x
    d=plate(q,L,.17,.80,(.088,.090),(.064,.068),2.7,.007,bul=.05); d=facet(d,q,.092-.026*np.clip(y/L,0,1))
    d=smax(d,-(z+.030+.30*np.maximum(out,0)),.005); d=smax(d,.36*L-y-1.1*(out+.020),.006)                       # cut away inside, open behind
    d=step(d,y,L*.62+.18*np.abs(x),.005); d=np.where(z>.0,groove(d,x-.034,.0028,.005),d)
    k=smax(box(q,(-.006,L*.42,.078),(.030,.052,.012),.004),np.abs(x+.006)*.7+(y-L*.42)*.72-.046,.002); d=np.minimum(d,k)
    return np.minimum(d,groove(smax(box(q,(-.078,L*.44,-.004),(.014,.056,.036),.005),out*.8+np.abs(z+.004)*.6-.100,.003),y-L*.36,.0024,.004))
def shin(p):
    q=loc(p,SN); L=SN[2]; x,y,z=q.T
    d=plate(q,L,.15,.88,(.059,.064),(.045,.050),2.6,.007,bul=.08); d=facet(d,q,.0610-.012*np.clip(y/L,0,1),k=.60)
    d=smax(d,-(z+.018),.005); d=step(d,y,L*.70+.35*np.abs(x),.005)
    r=smax(smax(box(q,(0,L*.44,.058),(.017,L*.27,.018),.004),np.abs(x)*.7+z*.7-.058,.002),np.abs(x)+(y-L*.71)*.5-.016,.002); d=np.minimum(d,r)
    d=np.where(np.abs(x)>.02,groove(d,y-L*.34-.5*np.abs(x),.0026,.005),d)
    c=smax(plate(q,L,.30,.84,(.058,.068),(.046,.054),2.6,.006),z+.032,.004); c=groove(c,y-L*.56,.0026,.004); d=np.minimum(d,c)         # calf plate
    k=np.array(KN); w=p-k; kx=np.abs(w[:,0]); kn=smax(ell(p,k+[0,.004,.018],(.052,.068,.058)),-(w[:,2]-.012),.004); kn=smax(kn,kx*.62+w[:,2]*.78-.066,.003); kn=smax(kn,np.abs(w[:,1])*.55+w[:,2]*.83-.068,.003)
    kn=groove(kn,w[:,1]+.030-.4*kx,.0026,.005); return np.minimum(d,kn)
def boot(p):
    c=np.array(AN); x=p[:,0]-c[0]-.10*np.clip(p[:,2],0,1); y,z=p[:,1],p[:,2]
    hw=.036+.011*np.clip((z+.03)/.10,0,1)-.030*np.clip((z-.095)/.09,0,1)**1.4-.012*np.clip((-z-.03)/.05,0,1)
    top=.105-.62*np.clip(z-.005,0,.105)-.12*np.clip(z-.11,0,.1)
    b=smax(smax(np.abs(x)-hw,np.abs(z-.040)-.118,.026),smax((y-top)*.85,-(y-.020),.012),.014); b=smax(b,np.abs(x)*.75+(y-top)*.66-hw*.60,.006)
    sole=smax(smax(np.abs(x)-hw-.005,np.abs(z-.040)-.124,.028),np.abs(y-.0125)-.0115,.003); sole=np.where(y<.011,groove(sole,((z+.2)%.022)-.011,.0035,.006),sole)
    toe=smax(smax(b-.0045,-(z-.098+.25*np.abs(x)),.003),.026-y,.003); heel=smax(smax(b-.004,z+.040,.003),y-.070,.003)
    q=np.c_[x,y,z-c[2]]; cuff=plate(q,1,.080,.175,(.047,.054),(.050,.055),2.7,.006); cuff=step(cuff,-y,-.105,.004)
    d=np.minimum(np.minimum(smin(b,cuff,.008),sole),np.minimum(toe,heel))
    strap=smax(np.abs(smax(b,-9+0*x,.01))-.0045,np.abs(z-.040-.4*(y-.06))-.013,.002); return np.minimum(d,smax(strap,.03-y,.003))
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
    F=frame((-.203,.86,-.005),(-.213,.66,.008),(-1,0,0)); q=loc(p,F)
    d=box(q,(0,.09,0),(.03,.075,.02),.008); d=np.minimum(d,box(q,(0,.0,0),(.017,.04,.012),.006)); d=np.minimum(d,box(q,(.026,-.02,0),(.03,.014,.012),.005))
    return groove(groove(d,q[:,1]-.05,.0025,.004),q[:,1]-.13,.0025,.004)
def tool(p):      # on the left hip
    F=frame((.203,.88,-.012),(.211,.72,-.006),(1,0,0)); q=loc(p,F)
    d=box(q,(0,.06,0),(.026,.05,.019),.008); d=np.minimum(d,cyl(q,(0,.13,0),(0,1,0),.015,.032)); d=np.minimum(d,box(q,(.02,.03,0),(.022,.014,.012),.005))
    return groove(d,q[:,1]-.075,.0025,.004)
# name, function, low corner, high corner, grid step, part id, also mirrored
JOBS=[(undersuit,(-.4,.05,-.16),(.4,1.7,.16),.0056,0,0),(hand,(.26,.72,-.03),(.46,1.02,.17),.0022,0,1),
      (helmet,(-.13,1.58,-.17),(.13,1.9,.16),.0024,1,0),(visor,(-.12,1.67,0),(.12,1.8,.16),.0022,2,0),
      (torso,(-.21,1.0,-.15),(.21,1.6,.17),.0030,3,0),(belt,(-.18,.8,-.14),(.18,1.03,.14),.0026,3,0),
      (upperarm,(.12,1.18,-.12),(.37,1.6,.11),.0025,4,1),(forearm,(.21,.93,-.11),(.42,1.29,.14),.0024,4,1),
      (thigh,(-.01,.52,-.12),(.25,.92,.13),.0026,5,1),(shin,(.04,.1,-.11),(.23,.62,.13),.0026,5,1),
      (boot,(.07,-.01,-.12),(.24,.2,.2),.0024,5,1),(backpack,(-.2,1.15,-.28),(.2,1.54,-.09),.003,6,0),
      (rifle,(-.25,.88,-.3),(.24,1.75,-.22),.0026,7,0),(rifle2,(-.24,.88,-.3),(.25,1.75,-.22),.0026,8,0),
      (sidearm,(-.27,.62,-.08),(-.14,.93,.09),.0022,9,0),(tool,(.15,.68,-.07),(.27,.92,.07),.0022,10,0),
      (head,(-.1,1.5,-.12),(.1,1.87,.12),.0024,11,0)]
def main():
    # The grid step is multiplied by this: larger is coarser and smaller.
    quality=float(sys.argv[1]) if len(sys.argv)>1 else 1.7
    t=time.time(); parts=[]
    for f,lo,hi,h,i,m in JOBS:
        r=mesh(f,lo,hi,h*quality); parts.append((i,[r,mirror(r)] if m else [r]))
    allx=np.concatenate([x for _,ms in parts for x,_,_ in ms])
    c=(allx.max(0)+allx.min(0))/2; s=float(np.abs(allx-c).max())
    out=[b'GCF1',struct.pack('<I4f',len(parts),*c,s)]; tris=0
    for i,ms in parts:
        o=np.cumsum([0]+[len(x) for x,_,_ in ms]); X=np.concatenate([m[0] for m in ms]); N=np.concatenate([m[1] for m in ms]); T=np.concatenate([m[2]+k for m,k in zip(ms,o)])
        assert len(X)<65536,(i,len(X))
        V=np.zeros(len(X),dtype=[('p','<i2',3),('u','<i2'),('n','i1',4)]); V['p']=np.round((X-c)/s*32767); V['n'][:,:3]=np.round(N*127)
        out+=[struct.pack('<3I',i,len(X),T.size),V.tobytes(),T.astype('<u2').tobytes()]; tris+=len(T)
    path=os.path.join(os.path.dirname(os.path.abspath(__file__)),'..','..','crates','gc-app','assets','figure.bin')
    data=b''.join(out); open(path,'wb').write(data)
    print(f'{tris} triangles, {len(data)/1e6:.1f} MB, {time.time()-t:.0f} s')
if __name__=='__main__': main()
