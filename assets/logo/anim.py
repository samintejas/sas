"""Frames of the logo's animation: a live waveform between two ports writes the word.
anim.py <out dir> <from frame> <to frame> <width> <height> [bg]"""
import sys,re,math,subprocess,numpy as np
from cable import *
out,a,b,WW,HH=sys.argv[1],int(sys.argv[2]),int(sys.argv[3]),int(sys.argv[4]),int(sys.argv[5]); BG=sys.argv[6] if len(sys.argv)>6 else None
FPS=60
# seconds on the animation's own clock
OUT,SHOOT,LAND=0.00,0.10,0.55     # the first port; the line leaves it; reaches the second
WRITE,DONE=0.95,2.10              # writing the word; the cable is in
INK='#f4f4f5';ACC=(255,194,74);DARK='#0c0c0c'
P,ix,x0,x1=word(R0,LEAD)
# the path as points a unit apart
def flat(d):
    t=re.findall(r'[MLC]|-?\d+\.?\d*',d);pts=[];i=0
    while i<len(t):
        c=t[i];i+=1;n={'M':1,'L':1,'C':3}[c]
        v=[(float(t[i+2*k]),float(t[i+2*k+1])) for k in range(n)];i+=2*n
        if c=='M': pts.append(v[0])
        elif c=='L': pts+= [tuple(np.array(pts[-1])*(1-s)+np.array(v[0])*s) for s in np.linspace(0,1,40)[1:]]
        else:
            p=np.array(pts[-1]);q1,q2,q3=map(np.array,v)
            pts+=[tuple((1-s)**3*p+3*(1-s)**2*s*q1+3*(1-s)*s*s*q2+s**3*q3) for s in np.linspace(0,1,60)[1:]]
    p=np.array(pts);d=np.r_[0,np.cumsum(np.hypot(*np.diff(p,axis=0).T))]
    k=np.r_[True,np.diff(d)>1e-6];L=d[-1];u=np.arange(0,L,1.0)
    return np.c_[np.interp(u,d[k],p[k,0]),np.interp(u,d[k],p[k,1])],L
PTS,LEN=flat(P)
TAN=np.gradient(PTS,axis=0);TAN/=np.maximum(np.hypot(*TAN.T),1e-6)[:,None];NRM=np.c_[-TAN[:,1],TAN[:,0]]
A,B=np.array([x0,0.]),np.array([x1,-100.])
cl=lambda x:min(max(x,0.),1.)
ease=lambda x:(lambda t:t*t*t*(10-15*t+6*t*t))(cl(x))
def back(x,s=2.2):  # comes in a little too far, and settles
    x=cl(x)-1;return 1+(s+1)*x**3+s*x*x
def wave(x,t):  # what runs along the live line
    return (.62*np.sin(x*.050-t*15)+.30*np.sin(x*.093-t*23+1)+.16*np.sin(x*.171-t*34+2))
def poly(p): return 'M'+' L'.join(f'{x:.2f},{y:.2f}' for x,y in p)
def frame(t):
    o=[]
    def stroke(p,w,col,op=1): o.append(f'<path d="{poly(p)}" stroke="{col}" stroke-width="{w:.2f}" stroke-opacity="{op:.3f}"/>')
    acc='#%02x%02x%02x'%ACC
    w=W
    s=ease((t-WRITE)/(DONE-WRITE)) if t<DONE else 1.
    # written
    n=int(s*len(PTS))
    pen=PTS[min(n,len(PTS)-1)]
    if n>1:
        k=np.arange(n);d=n-k
        # still ringing just behind the pen, and a shake when the cable goes in
        q=5.5*np.exp(-d/70.)*np.sin(d*.085-t*40)*(1-s)**.3*(1-np.exp(-d/12.))
        if t>=DONE: q=q*0
        e=np.minimum(1,np.minimum(k,n-k)/30.)
        if t>=DONE: q=3.2*math.exp(-(t-DONE)*6.5)*np.sin(PTS[:n,0]*.030+(t-DONE)*55)*e
        stroke((PTS[:n]+np.c_[q*0,q] if t>=DONE else PTS[:n]+NRM[:n]*q[:,None])[::2 if n>40 else 1].tolist()+([pen.tolist()] if t<DONE else [PTS[-1].tolist()]),w,INK)
    # the live line, from the pen to the other port
    if SHOOT<=t<DONE:
        head=ease((t-SHOOT)/(LAND-SHOOT))
        start=A if n<=1 else pen
        u=np.linspace(0,1,260)*head
        bx=start[0]+(B[0]-start[0])*u; by=start[1]+(B[1]-start[1])*(u*u*(3-2*u))
        span=math.hypot(*(B-start))
        win=np.sin(np.pi*np.clip(u/max(head,1e-3),0,1))**.8
        loud=min(1,(t-SHOOT)/.3)*min(1,span/420)*(1+.25*math.sin(t*9))
        y=by+wave(bx,t)*win*62*loud
        stroke(np.c_[bx,y],w,INK)
    # ports
    r=w*.92*back((t-OUT)/.35)
    if r>0.3: o.append(f'<circle cx="{A[0]}" cy="0" r="{r:.2f}" fill="{BG or DARK}" stroke="{INK}" stroke-width="{w*.5*min(1,r/8):.2f}"/>')
    if t>LAND-.12:
        g=back((t-LAND+.12)/.35)
        f=cl((t-DONE)/.10)
        rr=w*.92*g+w*.25*f+w*.35*math.exp(-max(t-DONE,0)*7)*f
        if f<1: o.append(f'<circle cx="{B[0]}" cy="-100" r="{max(rr,0):.2f}" fill="{BG or DARK}" stroke="{acc}" stroke-width="{w*.5*cl(g):.2f}"/>')
        if f>0: o.append(f'<circle cx="{B[0]}" cy="-100" r="{max(rr,0):.2f}" fill="{acc}" stroke="none" fill-opacity="{f:.3f}"/>')
    d=t-DONE
    if d>0:
        # a ring goes out from the port; the signal runs back through the word
        q=cl(d/.75)
        if q<1: o.append(f'<circle cx="{B[0]}" cy="-100" r="{w*1.2+95*(1-(1-q)**3):.2f}" stroke="{acc}" stroke-width="{5*(1-q):.2f}" stroke-opacity="{.8*(1-q):.3f}"/>')
        for t0,dur in ((.10,1.0),(1.69,1.0)):   # (and once more, a bar on)
            z=(d-t0)/dur
            if 0<z<1.25:
                h=(1-ease(z))*LEN if z<1 else 0
                h=ease(z)*LEN*1.0
                tail=420*math.sin(math.pi*min(z,1))+20
                for j in range(14):
                    i0=int(max(0,h-tail*(j+1)/14));i1=int(min(len(PTS)-1,h))
                    if i1-i0>1: stroke(PTS[i0:i1+1:2],w*.999,acc,.13*(1-max(z-1,0)*4))
                if z<1: pass
        # the dot of the i drops in
        g=back((d-.02)/.38,3.2)
        if g>0: o.append(f'<circle cx="{ix}" cy="{-142-26*(1-ease(d/.3)):.2f}" r="{w*.72*max(g,0):.2f}" fill="{acc}" stroke="none"/>')
    # the camera comes in a little all along
    z=(WW*.54/(x1-x0))*(1+.035*ease((t+.3)/6))
    cx,cy=(x0+x1)/2,-45
    bg=f'<rect width="{WW}" height="{HH}" fill="{BG}"/>' if BG else ''
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{WW}" height="{HH}">{bg}<g transform="translate({WW/2},{HH/2}) scale({z:.5f}) translate({-cx},{-cy})" '
            f'fill="none" stroke-linecap="round" stroke-linejoin="round">'+''.join(o)+'</g></svg>')
for f in range(a,b):
    p=subprocess.run(['rsvg-convert','-o',f'{out}/{f:04d}.png'],input=frame(f/FPS).encode(),check=True)
