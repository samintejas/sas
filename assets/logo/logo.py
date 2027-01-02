"""The Signals logo: two linked rings, and the name in Syne.

logo.py svg <dir>                                    writes the SVG files
logo.py frames <dir> <part> <parts> <width>          draws the animation, 60 frames a second, as PNG files
    (run it once for every part, from 0, to share the work)

The rings hook into each other on a downbeat of the song, 1.47 seconds in (143 beats a minute).
Needs pillow, numpy and fonttools. The font is under the SIL Open Font License (OFL.txt).
"""
import sys,os,math
import numpy as np
from PIL import Image,ImageDraw,ImageFont
HERE=os.path.dirname(os.path.abspath(__file__)); TTF=HERE+'/syne.ttf'
BG,INK=(12,12,12),(242,242,242); B=60/143; WORD='sıgnals'; TRACK=.012; WEIGHT=700
START=56.5-57.97; FRAMES=361      # seconds from the downbeat on which the rings hook
P=math.pi; cl=lambda x:max(0,min(1,x)); pr=lambda t,a,d:cl((t-a)/d); oc=lambda x:1-(1-x)**4; io=lambda x:4*x**3 if x<.5 else 1-(2-2*x)**3/2
def spring(t,f,k): return 1-math.exp(-k*t)*math.cos(2*P*f*t) if t>0 else 0
_f={}
def font(px,w):
    k=(round(px,1),round(w))
    if k not in _f:
        if len(_f)>200:_f.clear()
        f=ImageFont.truetype(TTF,k[0]); f.set_variation_by_axes([k[1]]); _f[k]=f
    return _f[k]
_d={}
def dot(w):   # centre and radius of the i's dot, in ems
    k=round(w)
    if k not in _d:
        im=Image.new('L',(900,1300)); ImageDraw.Draw(im).text((200,1000),'i',font=font(1000,w),fill=255,anchor='ls'); a=np.array(im)>127
        r=np.where(a.any(1))[0]; g=np.where(np.diff(r)>1)[0][0]; c=np.where(a[r[0]:r[g]+1].any(0))[0]
        _d[k]=((c[0]+c[-1]+1-400)/2000,(r[0]+r[g]+1-2000)/2000,(c[-1]+1-c[0])/2000*1.07)
    return _d[k]
def layout(size,w):
    f=font(1000,w); x=0; o=[]
    for c in WORD: o.append(x*size); x+=f.getlength(c)/1000+TRACK
    return o,(x-TRACK)*size
XH=-font(1000,WEIGHT).getbbox('x',anchor='ls')[1]/1000
LR,LW,LE,LG=.70,.155,.42,.055     # the rings: radius, half width, half the distance of the centres, gap
REL,HW=.43,LE+LR+LW     # size of the mark, and half its width
SIZE=235; GAP=SIZE*.30; TW=layout(SIZE,WEIGHT)[1]; BASE=540+XH*SIZE/2; GREY=(128,128,128)
def links(im,k,cx,cy,R,e=LE,flip=1,g1=1,g2=1,woven=True,grey=GREY,ink=INK):
    q=R*(e+LR+LW+.15); h=R*1.15
    x0,y0,x1,y1=[int(v) for v in(max(0,(cx-q)*k),max(0,(cy-h)*k),min(im.width,(cx+q)*k),min(im.height,(cy+h)*k))]
    X,Y=np.meshgrid(((np.arange(x0,x1,dtype=np.float32)+.5)/k-cx)/R,((np.arange(y0,y1,dtype=np.float32)+.5)/k-cy)/R); px=1/(k*R)
    def ring(c,g,f):
        f=max(.13,abs(f)); x=(X-c)/f; d=np.hypot(x,Y)+1e-6; slope=np.hypot(x/f,Y)/d     # (a turned ring is narrower)
        return (np.abs(d-LR*g)-LW*min(1,g))/slope
    a,b=ring(-e,g1,1),ring(e,g2,flip); A,Bm=np.clip(.5-a/px,0,1),np.clip(.5-b/px,0,1); up=np.clip(.5-Y/px,0,1) if woven else 1
    if g1<=0: A=A*0
    if g2<=0: Bm=Bm*0
    if woven: A=A*(1-(1-up)*np.clip(.5-(b-LG)/px,0,1))
    if g1>0: Bm=Bm*(1-up*np.clip(.5-(a-LG)/px,0,1))
    for m,c in((Bm,grey),(A,ink)): im.paste(c,(x0,y0),Image.fromarray((m*255).astype(np.uint8)))
def scene(s,W,ss):     # s: seconds from the downbeat
    k=W/1920*ss; im=Image.new('RGB',(int(W*ss),int(W*9/16*ss)),BG)
    RAD=SIZE*REL; MW=RAD*HW; X0=960-(2*MW+GAP+TW)/2
    grow=spring(s+3*B+.05,1.9,7.5)
    if grow<=0: return im
    mv=io(pr(s,.95*B,1.3*B)); cx=960+(X0+MW-960)*mv
    # one ring; a second leaves it; they part, and hook into each other on the beat
    r=RAD*(1.9-.9*mv); e=1.35*oc(pr(s,-2*B-.05,.40))+.22*io(pr(s,-1.1*B,.55*B)); fall=pr(s,-.42*B,.42*B)**2.4; e+=(LE-e)*fall
    if s>0: e=LE-.24*math.exp(-8*s)*math.sin(2*P*2.6*s)
    for n in(4,8,12): e+=.075*math.exp(-6*(s-n*B))*math.sin(2*P*2.6*(s-n*B)) if s>n*B else 0      # a tug, every bar
    links(im,k,cx,540,r,e,math.cos(P*io(pr(s,-.95*B,.95*B))),grow,1 if s>-2*B-.05 else 0,woven=s>-1.1*B)
    st=1.75*B
    if s>st:
        x=X0+2*MW+GAP; M=Image.new('L',im.size,0); d=ImageDraw.Draw(M); w=max(400,min(800,400+(WEIGHT-400)*spring(s-st,1.15,5.2))); f=font(SIZE*k,w); xs,_=layout(SIZE,w)
        for i,ch in enumerate(WORD):
            y=max(-SIZE*.05,SIZE*1.1*(1-spring(s-st-.042*i,1.25,7.5))); d.text(((x+xs[i])*k,(BASE+y)*k),ch,font=f,fill=255,anchor='ls')
        M.paste(0,(0,int((BASE+SIZE*.27)*k),M.width,M.height)); im.paste(INK,(0,0),M)
        e=dot(w); dx,dy,dr=x+xs[1]+e[0]*SIZE,BASE+e[1]*SIZE,e[2]*SIZE; u=pr(s,2.2*B,.8*B); t=s-3*B
        if u>0:
            q=.38*math.exp(-12*t)*math.cos(8*P*t) if t>=0 else -.16*u; hx,hy=dr*(1+q),dr*(1-.8*q); py=dy-SIZE*1.5*(1-u*u)+(dr-hy if t>=0 else 0); a=cl(u*3)
            ImageDraw.Draw(im).ellipse([(dx-hx)*k,(py-hy)*k,(dx+hx)*k,(py+hy)*k],fill=tuple(round(b+(i-b)*a) for b,i in zip(BG,INK)))
    return im
def frame(s,W,ss=1.5,n=6):
    n=n if -1.45<s<1.75 else 1; a=0
    for i in range(n): a=a+np.asarray(scene(s+i/n*.55/60,W,ss),np.float32)
    return Image.fromarray((a/n+.5).astype(np.uint8)).resize((W,W*9//16),Image.LANCZOS)
# ---- the files
def wpath(size,x,base):
    from fontTools.ttLib import TTFont
    from fontTools.varLib.instancer import instantiateVariableFont
    from fontTools.pens.svgPathPen import SVGPathPen
    from fontTools.pens.transformPen import TransformPen
    f=instantiateVariableFont(TTFont(TTF),{'wght':WEIGHT}); g=f.getGlyphSet(); m=f.getBestCmap(); u=size/f['head'].unitsPerEm; xs,_=layout(size,WEIGHT); p=SVGPathPen(g,ntos=lambda v:f'{v:.2f}'.rstrip('0').rstrip('.'))
    for c,dx in zip(WORD,xs): g[m[ord(c)]].draw(TransformPen(p,(u,0,0,-u,x+dx,base)))
    return p.getCommands()
def svg(w,h,body): return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}">{body}</svg>\n'
def lpath(R,cx,cy):      # one link, open where the other passes over it, for the white ring; the grey one is the same turned around
    f=lambda v:f'{v:.3f}'.rstrip('0').rstrip('.'); Ro,Ri,Bo,Bi=LR+LW,LR-LW,LR+LW+LG,LR-LW-LG; d=2*LE
    def meet(r,b): x=(d*d+r*r-b*b)/(2*d); return x,math.sqrt(r*r-x*x)          # below the middle, from this ring's centre
    def out(sg,c):
        p=lambda q:f'{f(cx+sg*(q[0]-LE)*R)} {f(cy+sg*q[1]*R)}'; A,B_,C_,D_=meet(Ro,Bo),meet(Ro,Bi),meet(Ri,Bi),meet(Ri,Bo)
        return f'<path fill="{c}" d="M{p(A)}A{f(Ro*R)} {f(Ro*R)} 0 1 1 {p(B_)}A{f(Bi*R)} {f(Bi*R)} 0 0 1 {p(C_)}A{f(Ri*R)} {f(Ri*R)} 0 1 0 {p(D_)}A{f(Bo*R)} {f(Bo*R)} 0 0 0 {p(A)}Z"/>'
    return out
def files(o):
    os.makedirs(o,exist_ok=True); size=270; wd=layout(size,WEIGHT)[1]; e=dot(WEIGHT); ex=layout(size,WEIGHT)[0][1]; pad=36
    R=size*REL; mw=R*HW; gap=size*.30
    def mark(R,cx,cy,c,grey): out=lpath(R,cx,cy); return out(-1,grey)+out(1,c)
    def word(x,base,c): return f'<path fill="{c}" d="{wpath(size,x,base)}"/><circle fill="{c}" cx="{x+ex+e[0]*size:.2f}" cy="{base+e[1]*size:.2f}" r="{e[2]*size:.2f}"/>'
    def save(name,w,h,body): open(f'{o}/{name}.svg','w').write(svg(w,h,body))
    for name,c,gr in(('on-dark','#f2f2f2','#808080'),('on-light','#141414','#8c8c8c')):
        save(f'signals-{name}',round(2*pad+2*mw+gap+wd),300,mark(R,pad+mw,150,c,gr)+word(pad+2*mw+gap,150+XH*size/2,c))
        W=round(2*pad+wd); R2=size*.66; save(f'signals-stacked-{name}',W,round(pad*2+R2*2.2+size*1.22),mark(R2,W/2,pad+R2*1.1,c,gr)+word(pad,pad+R2*2.2+size*.92,c))
        save(f'symbol-{name}',512,512,mark(180,256,256,c,gr))
    for name,R in(('icon',132),('icon-small',160)): save(name,512,512,'<rect width="512" height="512" rx="112" fill="#161616"/>'+mark(R,256,256,'#f2f2f2','#808080'))
if __name__=='__main__':
    if sys.argv[1]=='svg': files(sys.argv[2])
    else:
        o,part,n,W=sys.argv[2],*map(int,sys.argv[3:6])
        for i in range(part,FRAMES,n):
            p=f'{o}/{i:04d}.png'
            if not os.path.exists(p): frame(START+i/60,W).save(p+'.part','PNG',compress_level=1); os.rename(p+'.part',p)
