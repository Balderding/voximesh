"""Sheets for a voximesh uwr batch output dir (read-only use of the uwr game folder's tools and pictures).
Environment: VOXIMESH_BLENDER = blender executable, VOXIMESH_UWR = the uwr game folder (holds data/ and
work/weapons3d/), VOXIMESH_PY = python with PIL for uwr's collage script (default: this python).
  python sheet.py BATCHDIR OUTPREFIX [--per 24] [--jobs 8]
Steps: (1) in-game 32x32 pictures copied to BATCHDIR/../pics-<name> (missing ones = 2x of the 16 px original),
(2) uwr render_models.py (3/4 front/back), (3) sprite_cam.py (sprite camera), (4) uwr collage3.py in chunks.
Writes OUTPREFIX-01.png, -02.png ... (5 labelled columns: original | 32x32 | sprite camera | 3/4 front | 3/4 back)."""
import os, sys, subprocess, shutil, argparse
from PIL import Image
def need(name):
    v = os.environ.get(name)
    if not v:
        sys.exit(f'{name} is not set (see the README, section Pictures)')
    return v
BL = need('VOXIMESH_BLENDER')
UWR = need('VOXIMESH_UWR')
W = UWR.rstrip('/\\') + '/work/weapons3d/'
PY = os.environ.get('VOXIMESH_PY') or sys.executable
HERE = os.path.dirname(os.path.abspath(__file__))
NOWIN = 0x08000000
ap = argparse.ArgumentParser()
ap.add_argument('batch'); ap.add_argument('out')
ap.add_argument('--per', type=int, default=24); ap.add_argument('--jobs', type=int, default=8)
a = ap.parse_args()
batch = os.path.abspath(a.batch)
ids = sorted(f[:3] for f in os.listdir(batch) if f.endswith('.obj'))
name = os.path.basename(batch)
base = os.path.dirname(batch)
pics, rdir, pdir = (os.path.join(base, f'{p}-{name}') for p in ('pics', 'render', 'proof'))
os.makedirs(pics, exist_ok=True)
failed = False
for i in ids:   # read-only copy of the in-game pictures
    src = f'{UWR}/data/newsprites3d/objects/{i}.png'
    dst = f'{pics}/{i}.png'
    if os.path.exists(src):
        shutil.copyfile(src, dst)
    else:
        orig = f'{UWR}/data/sprites/objects/{i}.png'
        if not os.path.exists(orig):
            print(f'missing picture for {i}: {orig}', file=sys.stderr)
            failed = True
            continue
        im = Image.open(orig).convert('RGBA')
        im.resize((im.width * 2, im.height * 2), Image.NEAREST).save(dst)
env = dict(os.environ, RM_RES='600', RM_EXPOSURE='0.8')
def run_parallel(script, outdir, e):
    chunks = [ids[k::a.jobs] for k in range(a.jobs)]
    global failed
    ps = [subprocess.Popen([BL, '-b', '--factory-startup', '--python', script, '--', batch, outdir, ','.join(c)],
                           env=e, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, creationflags=NOWIN)
          for c in chunks if c]
    for p in ps:
        _, err = p.communicate()
        if p.returncode != 0:
            print(f'blender failed ({p.returncode}) running {os.path.basename(script)}:',
                  err.decode(errors='replace')[-300:], file=sys.stderr)
            failed = True
run_parallel(W + 'render_models.py', rdir, env)
run_parallel(os.path.join(HERE, 'sprite_cam.py'), pdir, env)
n = 0
for k in range(0, len(ids), a.per):
    n += 1
    out = f'{a.out}-{n:02d}.png'
    r = subprocess.run([PY, W + 'collage3.py', out, pics, pdir, rdir] + ids[k:k + a.per],
                       creationflags=NOWIN, capture_output=True, text=True)
    print(out, r.stdout.strip(), r.stderr.strip()[-200:])
    if r.returncode != 0:
        print(f'collage failed ({r.returncode}) for {out}', file=sys.stderr)
        failed = True
if failed:
    sys.exit(1)
