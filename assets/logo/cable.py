"""The Signals logo: the word as one patch cable, from a port to a port.
`python3 cable.py` writes the svg files beside it."""
import pathlib
K=0.5523
def q(x0,y0,x1,y1,first):
    # a quarter of an ellipse; first: 'h' leaves level, 'v' leaves upright
    if first=='h': return f"C{x0+(x1-x0)*K:.2f},{y0} {x1},{y1-(y1-y0)*K:.2f} {x1},{y1} "
    return f"C{x0},{y0+(y1-y0)*K:.2f} {x1-(x1-x0)*K:.2f},{y1} {x1},{y1} "
def S(x):   # from the bottom middle up to the top middle
    return (f"C{x+65},0 {x+82},-10 {x+82},-27 C{x+82},-43 {x+64},-47 {x+42},-50 "
            f"C{x+20},-53 {x+2},-57 {x+2},-73 C{x+2},-90 {x+19},-100 {x+42},-100 ")
def bowl(x):  # arrives at the left going up, leaves at the right going down
    a,b=48,50; c=x+a
    up=q(x,-50,c,-100,'v')+q(c,-100,x+2*a,-50,'h')
    back=q(x+2*a,-50,c,-100,'v')+q(c,-100,x,-50,'h')+q(x,-50,c,0,'v')+q(c,0,x+2*a,-50,'h')
    return up+back
def word(R=27, lead=70, spur=False):
    p=f"M{-lead},0 L42,0 "+S(0)
    i=82+R+10
    p+=f"L{i-R},-100 "+q(i-R,-100,i,-100+R,'h')+f"L{i},{-R} "+q(i,-R,i+R,0,'v')
    g=i+2*R; p+=q(i+R,0,g,-R,'h')+f"L{g},-50 "+bowl(g)
    r=g+96
    if spur: p+=f"L{r},-100 L{r},-50 "
    n=r+2*R-2
    p+=(f"L{r},14 C{r},47 {r-20},64 {r-46},64 C{r-70},64 {r-86},55 {r-86},41 C{r-86},23 {r-58},21 {r-26},15 "
        f"C{r+16},8 {n},-2 {n},{-R-14} ")
    p+=f"L{n},-100 L{n},-54 "+q(n,-54,n+43,-100,'v')+q(n+43,-100,n+86,-54,'h')
    p+=f"L{n+86},{-R} "+q(n+86,-R,n+86+R,0,'v'); a=n+86+2*R
    p+=q(n+86+R,0,a,-R,'h')+f"L{a},-50 "+bowl(a); r=a+96
    if spur: p+=f"L{r},-100 L{r},-50 "
    p+=f"L{r},{-R} "+q(r,-R,r+R,0,'v'); l=r+2*R
    p+=q(r+R,0,l,-R,'h')+f"L{l},-148 L{l},{-R} "+q(l,-R,l+R,0,'v')
    s=l+R+6; p+=f"L{s+42},0 "+S(s); e=s+82+lead*.55
    p+=f"L{e},-100"
    return p,i,-lead,e
def svg(p,i,a,e,w,col,bg,acc,port=1.0):
    r=w*.92*port
    return (f'<g fill="none" stroke="{col}" stroke-width="{w}" stroke-linecap="round" stroke-linejoin="round"><path d="{p}"/>'
     f'<path d="M{a+w*.92:g},0 h{w*.7:g}" stroke-linecap="butt"/></g>'
     f'<circle cx="{a}" cy="0" r="{r}" fill="{bg}" stroke="{col}" stroke-width="{w*.5}"/>'
     f'<circle cx="{e}" cy="-100" r="{r+w*.25}" fill="{acc}"/><circle cx="{i}" cy="-142" r="{w*.72}" fill="{acc}"/>')
W=17; R0=27; LEAD=58
def mark(w,col,bg,acc):
    """The symbol: an S patched from a port to a port, in a 200 box."""
    p=f"M{-34+w*1.42:g},0 L42,0 "+S(0)+"L118,-100"
    return f'<g transform="translate(67,136) scale(.74)">'+svg(p,0,-34,118,w,col,bg,acc).rsplit('<circle',1)[0]+'</g>'
def files():
    P=word(R0,LEAD)
    head=lambda x,y,w,h: f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{x:g} {y:g} {w:g} {h:g}">'
    x,w=P[2]-26,P[3]-P[2]+52
    for name,col,bg,acc in (("on-dark","#f4f4f5","none","#ffc24a"),("on-light","#111112","none","#f2a20c")):
        # (the cable starts at the port's edge: nothing is drawn inside it)
        yield f"signals-{name}.svg",head(x,-168,w,252)+svg(P[0].replace(f"M{P[2]},0",f"M{P[2]+W*1.42:g},0",1),*P[1:],W,col,bg,acc)+"</svg>"
        yield f"symbol-{name}.svg",head(0,0,200,200)+mark(21,col,bg,acc)+"</svg>"
    yield "icon.svg",head(0,0,200,200)+'<rect width="200" height="200" rx="46" fill="#161618"/>'+mark(23,"#f4f4f5","#161618","#ffc24a")+"</svg>"
if __name__=="__main__":
    for name,text in files(): (pathlib.Path(__file__).parent/name).write_text(text+"\n")
