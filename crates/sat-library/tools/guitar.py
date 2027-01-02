"""Makes instruments/electric-guitar from the npm package
tonejs-instrument-guitar-electric-wav.

usage: guitar.py <the unpacked package's folder> <instruments folder>

Needs ffmpeg, numpy and scipy.
"""
import sys,glob,os,subprocess,numpy as np
from scipy.io import wavfile
N={n:i for i,n in enumerate('C Cs D Ds E F Fs G Gs A As B'.split())}
src,out=sys.argv[1],sys.argv[2]+'/electric-guitar'
os.makedirs(out,exist_ok=True); rows=[]
for f in glob.glob(src+'/*.wav'):
    nm=os.path.basename(f)[:-4]; key=N[nm[:-1]]+12*(int(nm[-1])+1)
    r,x=wavfile.read(f); x=x.astype(float)/32768; x=x if x.ndim==1 else x.mean(1)
    f0=440*2**((key-69)/12); n=1<<20; y=x[int(.15*r):int(2*r)]; F=np.abs(np.fft.rfft(y*np.hanning(len(y)),n)); fr=np.fft.rfftfreq(n,1/r)
    # cents from the first three partials, by weight
    c=w=0
    for h in(1,2,3):
        m=(fr>f0*h*2**(-.7/12))&(fr<f0*h*2**(.7/12)); k=np.where(m)[0][F[m].argmax()]; c+=F[k]*1200*np.log2(fr[k]/(f0*h)); w+=F[k]
    c/=w; lv=10*np.log10((x[int(.03*r):int(.6*r)]**2).mean())
    rows.append((key,nm,c,lv)); subprocess.run(['ffmpeg','-y','-v','error','-i',f,'-ac','1','-map_metadata','-1','-fflags','+bitexact','-flags:a','+bitexact','-c:a','libvorbis','-q:a','6',f'{out}/{nm}.ogg'],check=True)
rows.sort(); L=[]
L.append('<global> ampeg_release=0.12 volume=6 amp_veltrack=60')
for i,(k,nm,c,lv) in enumerate(rows):
    lo=36 if i==0 else (rows[i-1][0]+k)//2+1; hi=96 if i+1==len(rows) else (k+rows[i+1][0])//2
    L.append(f'<region> sample={nm}.ogg pitch_keycenter={k} lokey={lo} hikey={hi} tune={-c:.0f} volume={6+max(-5,min(5,-20-lv)):.1f}'); print(nm,k,'%.1f cents %.1f dB'%(c,lv))
open(out+'/instrument.sfz','w').write('\n'.join(L)+'\n')
open(out+'/about.txt','w').write('''name: electric guitar
tags: pluck, real, bright
from: the electric guitar of tonejs-instruments, by nbrosowsky
link: https://github.com/nbrosowsky/tonejs-instruments
licence: CC BY 3.0
''')
