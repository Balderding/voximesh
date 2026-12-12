"""Sheets for a voximesh uwr batch output dir (read-only use of uwr's tools; nothing is written under X:/uwr).
  python sheet.py BATCHDIR OUTPREFIX [--per 24] [--jobs 8]
Steps: (1) in-game 32x32 pictures copied to BATCHDIR/../pics-<name> (missing ones = 2x of the 16 px original),
(2) uwr render_models.py (3/4 front/back), (3) sprite_cam.py (sprite camera), (4) uwr collage3.py in chunks.
Writes OUTPREFIX-01.png, -02.png ... (5 labelled columns: original | 32x32 | sprite camera | 3/4 front | 3/4 back)."""
import os, sys, subprocess, shutil, argparse
from PIL import Image
BL = 'O:/appsnotonc/blender/blender.exe'
W = 'X:/uwr/work/weapons3d/'
PY = 'X:/tools/pixelup/.venv/Scripts/python.exe'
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
for i in ids:   # read-only copy of the in-game pictures
    src = f'X:/uwr/data/newsprites3d/objects/{i}.png'
    dst = f'{pics}/{i}.png'
    if os.path.exists(src):
        shutil.copyfile(src, dst)
    else:
        im = Image.open(f'X:/uwr/data/sprites/objects/{i}.png').convert('RGBA')
        im.resize((im.width * 2, im.height * 2), Image.NEAREST).save(dst)
env = dict(os.environ, RM_RES='600', RM_EXPOSURE='0.8')
def run_parallel(script, outdir, e):
    chunks = [ids[k::a.jobs] for k in range(a.jobs)]
    ps = [subprocess.Popen([BL, '-b', '--factory-startup', '--python', script, '--', batch, outdir, ','.join(c)],
                           env=e, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, creationflags=NOWIN)
          for c in chunks if c]
    for p in ps:
        p.wait()
run_parallel(W + 'render_models.py', rdir, env)
run_parallel(os.path.join(HERE, 'sprite_cam.py'), pdir, env)
n = 0
for k in range(0, len(ids), a.per):
    n += 1
    out = f'{a.out}-{n:02d}.png'
    r = subprocess.run([PY, W + 'collage3.py', out, pics, pdir, rdir] + ids[k:k + a.per],
                       creationflags=NOWIN, capture_output=True, text=True)
    print(out, r.stdout.strip(), r.stderr.strip()[-200:])
