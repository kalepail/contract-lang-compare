"""Seconds to check, build and test the escrow, first from nothing and then after a one-line edit.

Usage: timing.py WORKDIR   (needs stellar, soro and blood on PATH)
Every edit is new, because Blood caches builds it has seen.
"""
import shutil, statistics, subprocess, sys, time
from pathlib import Path
R, W = Path(__file__).resolve().parent, Path(sys.argv[1]) / "timing"
L={
 'rust':(R/'rust-agent/escrow','src/lib.rs','escrow.state != OPEN','escrow.state + K != OPEN + K',
   {'check':'cargo check -q','build':'stellar contract build --out-dir out --optimize','tests':'cargo test -q'}),
 'soro':(R/'soro/escrow','escrow.soro','escrow.state == OPEN','escrow.state + K == OPEN + K',
   {'check':'soro check escrow.soro','build':'soro build escrow.soro --out o.wasm','tests':'soro test escrow.soro'}),
 'blood':(R/'blood-agent','escrow/escrow.blood','e.state != IS_OPEN','e.state + K != IS_OPEN + K',
   {'check':'blood check','build':'sh build.sh escrow','tests':'blood test escrow'}),
}
for lang,(src,f,a,b,cmds) in L.items():
    d=W/lang; shutil.rmtree(d,ignore_errors=True); shutil.copytree(src,d,ignore=shutil.ignore_patterns('target','build','.blood'))
    p=d/f; clean=p.read_text(); assert clean.count(a)==1
    n=0
    for name,cmd in cmds.items():
        ts=[]
        for i in range(6):
            n+=1; p.write_text(clean.replace(a,b.replace('K',str(n)))); t=time.time()
            r=subprocess.run(cmd,shell=True,cwd=d,capture_output=True,text=True); ts.append(time.time()-t)
            if r.returncode: print(lang,name,'FAILED',(r.stdout+r.stderr)[-400:]); break
        print(f'{lang:6}{name:7} first {ts[0]:6.2f}s   after an edit {statistics.median(ts[1:]):6.3f}s',flush=True)
