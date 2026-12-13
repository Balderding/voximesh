"""Before/after comparison sheet of two voximesh uwr batch output folders.
  python compare.py OLD_BATCH NEW_BATCH OUT.png [--labels "Plan 2" "Plan 3"] [--jobs 4]
One row per NNN present as NNN.obj in both folders:
  original sprite | OLD sprite-camera view | NEW sprite-camera view | OLD 3/4 front | NEW 3/4 front
The row label is the id plus each folder's report.json status / silhouette / colour / triangles.
Environment: VOXIMESH_BLENDER (Blender exe), VOXIMESH_UWR (uwr folder, read only),
VOXIMESH_SPRITES (folder of NNN-name.png originals). Renders are hidden Blender workbench (CPU) runs,
at most 4 processes with 2 threads each; intermediates go to compare-work/ beside OUT.png."""
import os, sys, json, subprocess, argparse
from concurrent.futures import ThreadPoolExecutor
from PIL import Image, ImageDraw, ImageFont

def need(name):
    v = os.environ.get(name)
    if not v:
        sys.exit(f'{name} is not set (see the README, section Pictures)')
    return v

NOWIN = 0x08000000 if os.name == 'nt' else 0
HERE = os.path.dirname(os.path.abspath(__file__))
BG = (52, 52, 56)
CELLBG = (66, 66, 71)
WHITE = (240, 240, 240)
GREY = (190, 190, 194)
AMBER = (255, 191, 0)
CELL, LABELW, GAP, HEAD, PAD = 240, 250, 6, 34, 10

def font(size):
    for n in ('arial.ttf', 'DejaVuSans.ttf', 'LiberationSans-Regular.ttf'):
        try:
            return ImageFont.truetype(n, size)
        except OSError:
            pass
    try:
        return ImageFont.load_default(size)
    except TypeError:
        return ImageFont.load_default()

def read_report(folder):
    p = os.path.join(folder, 'report.json')
    if not os.path.exists(p):
        return {}
    with open(p, encoding='utf-8') as f:
        rows = json.load(f)
    out = {}
    for r in rows:
        for o in r.get('outputs', []):
            if o.endswith('.obj'):
                out[o[:3]] = r
    return out

def render(blender, script, mdir, odir, ids, jobs, env, failures):
    os.makedirs(odir, exist_ok=True)
    chunks = [ids[k::jobs] for k in range(jobs) if ids[k::jobs]]
    return [(blender, script, mdir, odir, ','.join(c), env) for c in chunks]

def run_task(t):
    blender, script, mdir, odir, idl, env = t
    p = subprocess.run([blender, '-b', '--factory-startup', '-t', '2', '--python', script, '--', mdir, odir, idl],
                       env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, creationflags=NOWIN)
    if p.returncode != 0:
        return f'blender failed ({p.returncode}) on {os.path.basename(script)}: {p.stderr.decode(errors="replace")[-300:]}'
    return None

def fit(path, size):
    """Picture centred in a size x size cell on the cell colour; None file -> empty cell."""
    cell = Image.new('RGBA', (size, size), CELLBG + (255,))
    if path and os.path.exists(path):
        im = Image.open(path).convert('RGBA')
        s = min(size / im.width, size / im.height)
        im = im.resize((max(1, round(im.width * s)), max(1, round(im.height * s))), Image.LANCZOS)
        cell.alpha_composite(im, ((size - im.width) // 2, (size - im.height) // 2))
    return cell.convert('RGB')

def sprite_cell(path, size):
    cell = Image.new('RGBA', (size, size), CELLBG + (255,))
    if path and os.path.exists(path):
        im = Image.open(path).convert('RGBA')
        s = max(1, min(size // im.width, size // im.height))
        im = im.resize((im.width * s, im.height * s), Image.NEAREST)
        cell.alpha_composite(im, ((size - im.width) // 2, (size - im.height) // 2))
    return cell.convert('RGB')

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('old'); ap.add_argument('new'); ap.add_argument('out')
    ap.add_argument('--labels', nargs=2, default=['Old', 'New'])
    ap.add_argument('--jobs', type=int, default=4)
    a = ap.parse_args()
    blender, uwr, sprites = need('VOXIMESH_BLENDER'), need('VOXIMESH_UWR'), need('VOXIMESH_SPRITES')
    jobs = max(1, min(a.jobs, 4))
    old, new = os.path.abspath(a.old), os.path.abspath(a.new)
    ids_of = lambda d: {f[:3] for f in os.listdir(d) if f.endswith('.obj')}
    ids = sorted(ids_of(old) & ids_of(new))
    if not ids:
        sys.exit('no NNN.obj id is present in both folders')
    out = os.path.abspath(a.out)
    work = os.path.join(os.path.dirname(out), 'compare-work')
    env = dict(os.environ, RM_RES='600', RM_EXPOSURE='0.8')
    dirs = {}
    tasks = []
    for tag, mdir in (('old', old), ('new', new)):
        dirs[tag] = (os.path.join(work, tag + '-cam'), os.path.join(work, tag + '-views'))
        tasks += render(blender, os.path.join(HERE, 'sprite_cam.py'), mdir, dirs[tag][0], ids, jobs, env, None)
        tasks += render(blender, os.path.join(HERE, 'blender_views.py'), mdir, dirs[tag][1], ids, jobs, env, None)
    with ThreadPoolExecutor(max_workers=jobs) as ex:   # never more than 4 Blender processes at once
        errs = [e for e in ex.map(run_task, tasks) if e]
    for e in errs:
        print(e, file=sys.stderr)
    reps = (read_report(old), read_report(new))
    origs = {f[:3]: os.path.join(sprites, f) for f in os.listdir(sprites) if f.lower().endswith('.png')}

    cols = ['Original sprite', f'{a.labels[0]} sprite camera', f'{a.labels[1]} sprite camera',
            f'{a.labels[0]} 3/4 front', f'{a.labels[1]} 3/4 front']
    rowh = CELL + GAP
    W = PAD * 2 + LABELW + 5 * (CELL + GAP)
    H = PAD * 2 + HEAD + len(ids) * rowh
    sheet = Image.new('RGB', (W, H), BG)
    d = ImageDraw.Draw(sheet)
    fh, fb, fs = font(18), font(16), font(14)
    x0 = PAD + LABELW
    for c, name in enumerate(cols):
        d.text((x0 + c * (CELL + GAP) + CELL // 2, PAD + HEAD - 6), name, font=fh, fill=WHITE, anchor='ms')
    missing = []
    for r, i in enumerate(ids):
        y = PAD + HEAD + r * rowh
        d.text((PAD, y + 4), i, font=font(26), fill=WHITE)
        ty = y + 40
        for lab, rep in zip(a.labels, reps):
            row = rep.get(i)
            d.text((PAD, ty), lab, font=fb, fill=WHITE)
            ty += 20
            if not row:
                d.text((PAD, ty), 'no report row', font=fs, fill=GREY)
                ty += 20
            else:
                st = row.get('status', '?')
                d.text((PAD, ty), st, font=fs, fill=WHITE if st == 'ok' else AMBER)
                d.text((PAD + 90, ty), f"{row.get('triangles', '?')} tri", font=fs, fill=GREY)
                ty += 18
                d.text((PAD, ty), f"sil {row.get('silhouette', '?')}  col {row.get('colour', '?')}", font=fs, fill=GREY)
                ty += 26
        files = [origs.get(i)]
        for tag in ('old', 'new'):
            files.append(os.path.join(dirs[tag][0], f'{i}-512.png'))
        for tag in ('old', 'new'):
            files.append(os.path.join(dirs[tag][1], f'{i}-q.png'))
        for c, p in enumerate(files):
            if not (p and os.path.exists(p)):
                missing.append((i, cols[c]))
            cell = sprite_cell(p, CELL) if c == 0 else fit(p, CELL)
            sheet.paste(cell, (x0 + c * (CELL + GAP), y))
    os.makedirs(os.path.dirname(out), exist_ok=True)
    sheet.save(out)
    print(f'{out}: {len(ids)} rows')
    for i, c in missing:
        print(f'missing picture {i} / {c}', file=sys.stderr)
    if errs or missing:
        sys.exit(1)

main()
