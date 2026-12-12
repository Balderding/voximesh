"""3-column sheets for Blender-target batch output: original sprite scaled | front | 3/4.
  python blender_sheet.py BATCHDIR OUTPREFIX [--per 12] [--jobs 8]"""
import os, sys, subprocess, argparse
from PIL import Image, ImageDraw, ImageFont
BL = 'O:/appsnotonc/blender/blender.exe'
HERE = os.path.dirname(os.path.abspath(__file__))
ap = argparse.ArgumentParser()
ap.add_argument('batch'); ap.add_argument('out')
ap.add_argument('--per', type=int, default=12); ap.add_argument('--jobs', type=int, default=8)
a = ap.parse_args()
batch = os.path.abspath(a.batch)
ids = sorted(f[:3] for f in os.listdir(batch) if f.endswith('.obj'))
rdir = os.path.join(os.path.dirname(batch), 'views-' + os.path.basename(batch))
ps = [subprocess.Popen([BL, '-b', '--factory-startup', '--python', os.path.join(HERE, 'blender_views.py'), '--',
                        batch, rdir, ','.join(ids[k::a.jobs])], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                       creationflags=0x08000000) for k in range(a.jobs) if ids[k::a.jobs]]
for p in ps:
    p.wait()
C = 360
font = ImageFont.truetype('arial.ttf', 18)
for n, k in enumerate(range(0, len(ids), a.per), 1):
    chunk = ids[k:k + a.per]
    S = Image.new('RGB', (3 * C, 30 + len(chunk) * (C + 26)), (40, 40, 48))
    d = ImageDraw.Draw(S)
    for j, h in enumerate(['original sprite (scaled)', '3D front', '3D 3/4']):
        d.text((j * C + 8, 6), h, fill=(235, 235, 235), font=font)
    for r, i in enumerate(chunk):
        y = 30 + r * (C + 26)
        d.text((8, y + 2), i, fill=(235, 235, 235), font=font)
        for j, p in enumerate([f'X:/uwr/data/sprites/objects/{i}.png', f'{rdir}/{i}-front.png', f'{rdir}/{i}-q.png']):
            im = Image.open(p).convert('RGBA').resize((C - 16, C - 16), Image.NEAREST if j == 0 else Image.LANCZOS)
            bg = Image.new('RGBA', im.size, (40, 40, 48, 255)); bg.alpha_composite(im)
            S.paste(bg.convert('RGB'), (j * C + 8, y + 24))
    S.save(f'{a.out}-{n:02d}.png'); print(f'{a.out}-{n:02d}.png', S.size)
