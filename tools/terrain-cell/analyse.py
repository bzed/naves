#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Reads the NCELL/NROAD lines of measure.c and compares them with the three cell rules."""
import sys
cells=[];roads=[]
for line in open(sys.argv[1]):
    t=line.split()
    if t[0]=='NCELL': cells.append(t)
    elif t[0]=='NROAD': roads.append(line)
# cell: corners rel h00: h10 h01 h11 ; samples (fu fv hs)
err={'bilinear':[], 'swne':[], 'nwse':[]}
nonplanar=0
for t in cells:
    x0,z0,h10,h01,h11=map(float,t[1:6])
    h00=0.0
    s=list(map(float,t[6:]))
    twist=abs(h00+h11-h10-h01)
    if twist<0.2: continue
    nonplanar+=1
    for i in range(0,len(s),3):
        u,v,hs=s[i:i+3]
        bil=h00*(1-u)*(1-v)+h10*u*(1-v)+h01*(1-u)*v+h11*u*v
        # SW-NE diagonal (0,0)-(1,1): triangle below (u>v): 00,10,11 ; above: 00,01,11
        if u>=v: a=h00+(h10-h00)*u+(h11-h10)*v
        else: a=h00+(h01-h00)*v+(h11-h01)*u
        # NW-SE diagonal (0,1)-(1,0): u+v<=1: 00,10,01 ; else 11,10,01
        if u+v<=1: b=h00+(h10-h00)*u+(h01-h00)*v
        else: b=h11+(h01-h11)*(1-u)+(h10-h11)*(1-v)
        err['bilinear'].append(abs(hs-bil)); err['swne'].append(abs(hs-a)); err['nwse'].append(abs(hs-b))
print('cells', len(cells), 'with twist>=0.2 m:', nonplanar)
for k,v in err.items():
    v.sort(); print(f'{k:9s} max {v[-1]:.4f} p50 {v[len(v)//2]:.4f}')
# roads
diffs=[]; nd=0
names={}
for line in roads:
    t=line.split()
    # shape name may contain spaces: numbers are the last 5+98 tokens
    nums=t[-(5+98):]
    vals=list(map(float,nums[5:]))
    terr=vals[0::2]; road=vals[1::2]
    d=[r-q for q,r in zip(terr,road)]
    m=max(abs(x) for x in d)
    diffs.append(m)
    nm=' '.join(t[1:len(t)-103]); names[nm]=names.get(nm,0)+1
    if m>0.01: nd+=1
diffs.sort()
print('road pieces', len(roads), 'max |road-terrain| along +-12m: p50 %.4f p90 %.4f max %.4f; pieces >1cm: %d'%(diffs[len(diffs)//2], diffs[int(len(diffs)*.9)], diffs[-1], nd))
print(sorted(names.items(), key=lambda x:-x[1])[:10])
