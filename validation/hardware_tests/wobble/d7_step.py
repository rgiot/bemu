#!/usr/bin/env python3
"""How far apart alternate lines are on the real photos of Shaker D7 (R2 moved from line to line).

bemu's screens (~/shaker_work/results, see validation/tools/shaker_report.py) are laid on the photos
(~/shaker_work/ref/real), their odd lines moved left by -3 to 5 pixels: `best` is the move that is most
like the photo, to be added to the step bemu draws. It reads a little high: 1.2 to 1.5 for a step of 1 and
2.0 to 2.5 for 2, on photos made from bemu's own screens.
"""
import cv2,numpy as np,sys
from pathlib import Path
from concurrent.futures import ProcessPoolExecutor
H=Path.home()/"shaker_work"; RS=[-3,-2,-1,0,1,2,3,4,5]
def one(j):
    cv2.setNumThreads(1); c,s=j
    be=cv2.imread(str(H/f"results/crtc{c}/D/D7_CRTC{c}_{s}.png")).astype(np.float32); ph=cv2.imread(str(H/f"ref/real/D7_CRTC{c}_{s}.webp"))
    if ph is None: return None
    ph=ph.astype(np.float32)[...,1]; g=be[...,2]                 # red of ours (paper against border), green of the photo
    # hatch zone rows (picture lines, each doubled)
    L=g[::2]; hz=[y for y in range(150,215) if (L[y][100:600]<60).mean()>.3 and (L[y][100:600]>200).mean()>.3]; runs=np.split(hz,np.flatnonzero(np.diff(hz)>1)+1); z=max(runs,key=len); y0,y1=int(z[0]),int(z[-1])
    # homography from the paper: corners of the picture in both
    soft=cv2.GaussianBlur(ph,(0,0),6); pb=(soft>0.5*(np.percentile(soft,97)+np.percentile(soft,30))).astype(np.uint8)
    k=ph.shape[1]/768.; W=np.array([[k*.965,0,ph.shape[1]*.02],[0,ph.shape[0]/544.*.965,ph.shape[0]*.02],[0,0,1]],np.float32)
    a=cv2.GaussianBlur(cv2.cvtColor(be,cv2.COLOR_BGR2GRAY),(0,0),4); b=cv2.GaussianBlur(ph,(0,0),4)
    n=lambda x:(x-x.mean())/x.std()
    try: _,W=cv2.findTransformECC(n(b).astype(np.float32),n(a).astype(np.float32),W,cv2.MOTION_HOMOGRAPHY,(3,300,1e-7),None,5) if False else cv2.findTransformECC(n(a).astype(np.float32),n(b).astype(np.float32),W,cv2.MOTION_HOMOGRAPHY,(3,400,1e-7),None,5)
    except cv2.error as e: return (c,s,"ecc")
    # the photo laid on our pixels, twice as fine
    S=np.diag([.5,.5,1]).astype(np.float32); fl=cv2.warpPerspective(ph,(W@S).astype(np.float32),(1536,1088),flags=cv2.INTER_CUBIC|cv2.WARP_INVERSE_MAP)
    out=[]
    for r in RS:
        im=L.copy()
        for y in range(y0,y1+1):
            if (y&1): im[y]=np.roll(L[y],-r)
        im=np.repeat(np.repeat(im,4,0),2,1); best=[]
        for sg in(1.6,2.4):
            t=cv2.GaussianBlur(im,(0,0),sigmaX=sg,sigmaY=sg); cs=[]
            for x in range(200,1300,120):
                T=t[y0*4+4:y1*4,x:x+110]; F=fl[max(0,y0*4-12):y1*4+16,x-24:x+134]
                m=cv2.matchTemplate(F,T,cv2.TM_CCOEFF_NORMED); cs.append(m.max())
            best.append(np.median(cs))
        out.append(max(best))
    return c,s,y0,y1,np.round(out,3)
if __name__=="__main__":
    J=[(c,s) for c in "012" for s in("A1","A2","A3","A4","A5","B1","B2","B3","B4","B5")]
    with ProcessPoolExecutor(8) as p:
        for z in p.map(one,J):
            if z and z[2]!="ecc":
                o=z[4]; i=int(o.argmax()); f=RS[i]
                if 0<i<len(RS)-1: d=o[i-1]-2*o[i]+o[i+1]; f+=.5*(o[i-1]-o[i+1])/d
                print(z[0],z[1],z[2],z[3],"best",round(f,2),o)
            else: print(z)
