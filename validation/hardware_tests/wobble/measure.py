#!/usr/bin/env python3
"""How straight each comb of WOBBLE is on real_ctm.jpg and real_gt65.jpg (numpy, scipy, opencv).

For each comb, the strength of the pattern that alternates from line to line against the comb's own:
0 where alternate lines are aligned. The upper row (steady) gives the scale. The boxes are the combs'
places on the photos, for a width of 2000 pixels.
"""
import pathlib

import cv2
import numpy as np

HERE = pathlib.Path(__file__).resolve().parent
P={"gt65":(str(HERE/"real_gt65.jpg"),[(330,395,570,560),(645,385,890,560),(962,378,1210,553),(1280,375,1520,553),(1588,385,1808,553)],[(350,712,585,910),(660,706,895,910),(970,700,1210,905),(1278,695,1512,900),(1580,692,1795,888)]),
   "ctm":(str(HERE/"real_ctm.jpg"),[(272,496,505,645),(580,494,812,650),(878,492,1112,652),(1180,490,1410,648),(1478,486,1700,635)],[(305,768,530,925),(592,770,820,935),(886,770,1106,935),(1172,765,1390,930),(1456,755,1675,915)])}
def jag(g,b):
    x0,y0,x1,y1=b; w=g[y0:y1,x0:x1].astype(float); w-=cv2.GaussianBlur(w,(0,0),14); w*=np.outer(np.hanning(w.shape[0]),np.hanning(w.shape[1]))
    N=2048; F=np.abs(np.fft.fft2(w,(N,N))); f=np.fft.fftfreq(N)
    def pk(cx,cy,r):
        i=np.arange(round((cy-r)*N),round((cy+r)*N)+1); j=np.arange(round((cx-r)*N),round((cx+r)*N)+1); s=F[np.ix_(i%N,j%N)]; a=np.unravel_index(s.argmax(),s.shape); return s.max(),j[a[1]]/N,i[a[0]]/N
    a0,fx,fy=pk(12.6/(x1-x0)*1.0,0,.012)
    return w,F,a0,fx,fy,pk
for n,(p,up,lo) in P.items():
    g=cv2.imread(p); print(n,g.shape); g=g[...,1] if n=="gt65" else cv2.cvtColor(g,cv2.COLOR_BGR2GRAY)
    R=[]
    for row in(up,lo):
        r=[]; nl=32 if row is up else 40
        for b in row:
            b=[round(v*g.shape[1]/2000) for v in b]; w,F,a0,fx,fy,pk=jag(g,b); h=(nl/2)/(b[3]-b[1])*.95   # half the line frequency
            a=[pk(fx,fy+s*h,.012)[0]/a0 for s in(1,-1)]; r.append(np.mean(a))
        R.append(r); print(np.round(r,3))
    k=np.arange(-1,4)
    # a shift d between alternate lines: side component / main one = tan(pi d/8), times the photo's blur, plus its floor
    mod=lambda d,B,c:np.hypot(B*np.abs(np.tan(np.pi*np.clip(np.abs(d),0,3.6)/8)),c)
    from scipy.optimize import least_squares
    s=least_squares(lambda q:np.r_[mod(k,q[0],q[1])-R[0]],[.3,.02]); 
    best=min((least_squares(lambda q:mod(k-q[0],q[1],q[2])-R[1],[m,s.x[0],abs(s.x[1])]) for m in(0,.5,1,1.5,2,2.5)),key=lambda z:z.cost)
    z0=min((least_squares(lambda q:mod(k-q[0],q[1],q[2])-R[0],[m,s.x[0],abs(s.x[1])]) for m in(-.5,0,.5)),key=lambda z:z.cost)
    print("steady row: zero at",round(z0.x[0],2),"  wobbling row: zero at",round(best.x[0],2),"resid",round(best.cost,4))
