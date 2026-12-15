"""Shared engine of compare.py, sheet.py and blender_sheet.py: free picture columns, hidden Blender renders,
one labelled sheet (or pages). Import it; it does nothing when run.

A column is `LABEL=KIND:PATH`. KIND says what PATH holds and how the cell is made:
  sprite     folder of <id>*.png pictures, scaled by whole factors without smoothing (pixel art);
             several folders joined by `;` are tried in order
  pic        ready pictures, scaled smoothly: a folder of <id>*.png, or a file pattern with {id}
  cam        voximesh uwr batch folder: the OBJ from the sprite camera (tools/sprite_cam.py)
  front, q, back, side, top
             batch folder (uwr or Blender target): framed view of the OBJ (tools/blender_views.py);
             q = 3/4 front, back = 3/4 back
  cam-tex, front-tex, q-tex, back-tex, side-tex, top-tex
             the same with the OBJ's texture shown (nearest filter, clamp to edge); flat OBJs stay flat
  vox-q, vox-side, vox-top, vox-front, vox-back
             folder of <id>*.stage0.vox (`voximesh --voxels`): the voxels as coloured cubes (tools/vox_views.py)
An id is the first 3 characters of a file name. Every program started here runs hidden."""
import hashlib, json, os, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
from PIL import Image, ImageDraw, ImageFont

NOWIN = 0x08000000 if os.name == 'nt' else 0   # CREATE_NO_WINDOW
HERE = os.path.dirname(os.path.abspath(__file__))
# sheet colours: greys, white and amber only
BG = (52, 52, 56)
CELLBG = (66, 66, 71)
WHITE = (240, 240, 240)
GREY = (190, 190, 194)
AMBER = (255, 191, 0)
LABELW, GAP, HEAD, PAD = 250, 6, 48, 10
MAX_JOBS = 4
VIEWS = ('front', 'q', 'back', 'side', 'top')
VOX_VIEWS = ('q', 'side', 'top', 'front', 'back')
KINDS = (['sprite', 'pic', 'cam', 'cam-tex'] + list(VIEWS) + [v + '-tex' for v in VIEWS]
         + ['vox-' + v for v in VOX_VIEWS])
VOX_SUFFIX = '.stage0.vox'


class SheetError(Exception):
    """A problem the user can fix (missing folder, Blender not found, bad column); the message says which."""


class Column:
    def __init__(self, label, kind, path):
        if kind not in KINDS:
            raise SheetError(f'column {label}: unknown kind {kind} (known: {", ".join(KINDS)})')
        if not path:
            raise SheetError(f'column {label}: no path')
        self.label, self.kind = label, kind
        if kind == 'sprite':
            self.paths = [os.path.abspath(p) for p in path.split(';') if p]
        else:
            self.paths = [os.path.abspath(path)]
        self.path = self.paths[0]
        self.pattern = kind == 'pic' and '{id}' in path
        if self.pattern:
            if not os.path.isdir(os.path.dirname(self.path)):
                raise SheetError(f'column {label}: folder {os.path.dirname(self.path)} does not exist')
        else:
            for p in self.paths:
                if not os.path.isdir(p):
                    raise SheetError(f'column {label}: folder {p} does not exist')

    @property
    def rendered(self):
        return self.kind not in ('sprite', 'pic')

    @property
    def group(self):
        """(script, model suffix, textured, view) of a rendered column."""
        k = self.kind
        if k.startswith('vox-'):
            return 'vox_views.py', VOX_SUFFIX, False, k[4:]
        tex = k.endswith('-tex')
        k = k[:-4] if tex else k
        if k == 'cam':
            return 'sprite_cam.py', '.obj', tex, 'cam'
        return 'blender_views.py', '.obj', tex, k


def parse_column(spec):
    """`LABEL=KIND:PATH` -> Column."""
    label, eq, rest = spec.partition('=')
    kind, colon, path = rest.partition(':')
    if not (eq and colon and label.strip()):
        raise SheetError(f'bad column "{spec}": write it as LABEL=KIND:PATH (kinds: {", ".join(KINDS)})')
    return Column(label.strip(), kind.strip(), path.strip())


def find_blender(given=None):
    """The Blender executable from the argument or VOXIMESH_BLENDER; a clear error when it is not there."""
    exe = given or os.environ.get('VOXIMESH_BLENDER')
    if not exe:
        raise SheetError('Blender is needed for the 3D columns: set VOXIMESH_BLENDER to the Blender '
                         'executable (or pass --blender)')
    if not os.path.isfile(exe):
        raise SheetError(f'Blender not found: {exe} is not a file (check VOXIMESH_BLENDER / --blender)')
    return exe


def need_dir(path, what):
    if not path or not os.path.isdir(path):
        raise SheetError(f'{what} {path or "(not given)"} does not exist')
    return os.path.abspath(path)


def ids_with(folder, suffix):
    return {f[:3] for f in os.listdir(folder) if f.endswith(suffix) and len(f) >= 3 + len(suffix)}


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
    """id -> report.json row of a batch folder ({} without a readable report)."""
    p = os.path.join(folder, 'report.json')
    if not os.path.isfile(p):
        return {}
    try:
        with open(p, encoding='utf-8') as f:
            rows = json.load(f)
    except (OSError, ValueError) as e:
        print(f'note: {p} is not readable ({e}); no report text for it', file=sys.stderr)
        return {}
    out = {}
    for r in rows if isinstance(rows, list) else []:
        for o in r.get('outputs', []):
            if o.endswith('.obj'):
                out[o[:3]] = r
    return out


def _run_blender(task):
    blender, script, args, env = task
    cmd = [blender, '-b', '--factory-startup', '-t', '2', '--python-exit-code', '1',
           '--python', os.path.join(HERE, script), '--'] + args
    try:
        p = subprocess.run(cmd, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                           creationflags=NOWIN, timeout=3600)
    except subprocess.TimeoutExpired:
        return f'blender timed out after 1 h on {script} ({args[0]})'
    except OSError as e:
        return f'blender could not be started ({e})'
    if p.returncode != 0:
        tail = [l for l in p.stdout.decode(errors='replace').splitlines() if l.strip()][-4:]
        return f'blender failed ({p.returncode}) on {script} for {args[0]}: ' + ' | '.join(tail)
    return None


def _fit_cell(path, size, pixel_art):
    """Picture centred in a size x size cell on the cell colour; a missing picture gives an empty cell."""
    cell = Image.new('RGBA', (size, size), CELLBG + (255,))
    if path:
        im = Image.open(path).convert('RGBA')
        s = min(size / im.width, size / im.height)
        if pixel_art and s > 1:   # whole-factor blow-up keeps the pixels square; then down to the cell if needed
            k = int(s) if s == int(s) or s >= 4 else int(s) + 1
            im = im.resize((im.width * k, im.height * k), Image.NEAREST)
            s = min(1.0, size / im.width, size / im.height)
        if s != 1:
            im = im.resize((max(1, round(im.width * s)), max(1, round(im.height * s))), Image.LANCZOS)
        cell.alpha_composite(im, ((size - im.width) // 2, (size - im.height) // 2))
    return cell.convert('RGB')


def _find_picture(col, i):
    if col.pattern:
        p = col.path.replace('{id}', i)
        return p if os.path.isfile(p) else None
    for d in col.paths:
        for f in sorted(os.listdir(d)):
            if f[:3] == i and f.lower().endswith('.png'):
                return os.path.join(d, f)
    return None


def _head(d, x, y, w, text):
    """Column label centred above its column: the largest size that fits, else two lines."""
    for size in (18, 16, 14, 13):
        f = font(size)
        if d.textlength(text, font=f) <= w - 4:
            d.text((x + w // 2, y + HEAD - 8), text, font=f, fill=WHITE, anchor='ms')
            return
    f = font(13)
    words, lines = text.split(), ['']
    for wd in words:
        t = (lines[-1] + ' ' + wd).strip()
        if d.textlength(t, font=f) <= w - 4 or not lines[-1]:
            lines[-1] = t
        else:
            lines.append(wd)
    lines = lines[:2] if len(lines) <= 2 else [lines[0], lines[1] + '...']
    for k, l in enumerate(lines):
        d.text((x + w // 2, y + HEAD - 8 - 16 * (len(lines) - 1 - k)), l, font=f, fill=WHITE, anchor='ms')


def _name_of(i, columns, reports):
    """`shortsword` for id 004, from an original picture's or the report input's file name."""
    for c in columns:
        if c.kind == 'sprite':
            p = _find_picture(c, i)
            stem = os.path.splitext(os.path.basename(p))[0] if p else ''
            if len(stem) > 4 and stem[3] in '-_ ':
                return stem[4:].replace('-', ' ')
    for _, rep in reports:
        stem = os.path.splitext(os.path.basename(str(rep.get(i, {}).get('input', ''))))[0]
        if len(stem) > 4 and stem[3] in '-_ ':
            return stem[4:].replace('-', ' ')
    return ''


def _render(columns, ids, work, blender, jobs):
    """Renders every 3D column (each gets its picture path as `template`); returns the error list."""
    groups = {}   # (script, folder, textured) -> views
    where = {}
    for k, c in enumerate(columns):
        if not c.rendered:
            continue
        script, _, tex, view = c.group
        key = (script, c.path, tex)
        groups.setdefault(key, [])
        if view not in groups[key]:
            groups[key].append(view)
        tag = hashlib.md5(c.path.lower().encode('utf-8')).hexdigest()[:8]
        odir = os.path.join(work, f'{os.path.basename(c.path)}-{tag}-{script[:-3]}{"-tex" if tex else ""}')
        where[key] = odir
        name = {'sprite_cam.py': '{id}-512.png', 'blender_views.py': '{id}-' + view + '.png',
                'vox_views.py': '{id}-vox-' + view + '.png'}[script]
        c.template = os.path.join(odir, name)
    tasks = []
    for (script, folder, tex), views in groups.items():
        odir = where[(script, folder, tex)]
        os.makedirs(odir, exist_ok=True)
        for f in os.listdir(odir):   # our own old renders of these ids: never show a stale picture
            if f[:3] in ids and f.endswith('.png'):
                os.remove(os.path.join(odir, f))
        env = dict(os.environ, RM_RES='600', RM_TEXTURE='1' if tex else '0')
        if script != 'vox_views.py':
            env.setdefault('RM_EXPOSURE', '0.8')
        for k in range(jobs):
            chunk = ids[k::jobs]
            if chunk:
                args = [folder, odir, ','.join(chunk)] + ([','.join(views)] if script != 'sprite_cam.py' else [])
                tasks.append((blender, script, args, env))
    with ThreadPoolExecutor(max_workers=jobs) as ex:   # never more than `jobs` Blender processes at once
        return [e for e in ex.map(_run_blender, tasks) if e]


def build_sheets(columns, out, ids=None, work=None, jobs=2, reports=None, per=0, cell=240, blender=None,
                 paged=False):
    """Builds the sheet(s). columns: list of Column. out: OUT.png, or a prefix when paged (PREFIX-01.png ...).
    ids: list, or None = the ids every 3D column has (every picture column when there is no 3D column).
    reports: list of (label, batch folder) shown in the row label, or None = every distinct batch folder.
    per: rows per page (0 = one sheet). Returns (files written, problems); problems is a list of text lines."""
    if not columns:
        raise SheetError('no columns')
    if not 64 <= cell <= 1024:
        raise SheetError(f'--cell {cell} is outside 64 to 1024')
    jobs = max(1, min(jobs, MAX_JOBS))
    rendered = [c for c in columns if c.rendered]
    if ids is None:
        sets = [ids_with(c.path, c.group[1]) for c in rendered]
        if not sets:
            sets = [{f[:3] for d in c.paths for f in os.listdir(d) if f.lower().endswith('.png')}
                    for c in columns if not c.pattern]
        if not sets:
            raise SheetError('give --ids: no column is a folder the ids could be read from')
        ids = sorted(set.intersection(*sets))
        if not ids:
            names = ', '.join(dict.fromkeys(c.path for c in (rendered or columns)))
            what = 'a model (<id>*.obj or <id>*.stage0.vox)' if rendered else 'a picture'
            raise SheetError(f'no id has {what} in every column folder: {names}')
    else:
        ids = sorted(dict.fromkeys(ids))
        if not ids or any(len(i) != 3 for i in ids):
            raise SheetError('ids are the first 3 characters of the file names, for example 004,060')
    out = os.path.abspath(out)
    outdir = os.path.dirname(out)
    work = os.path.abspath(work) if work else os.path.join(outdir, 'compare-work')
    problems = []
    if rendered:
        problems += _render(columns, ids, work, find_blender(blender), jobs)
    if reports is None:
        seen = []
        for c in rendered:
            if c.path not in seen:
                seen.append(c.path)
        reports = [(os.path.basename(p), p) for p in seen]
    reps = [(lab, read_report(need_dir(p, 'report folder'))) for lab, p in reports]
    reps = [(lab, r) for lab, r in reps if r]

    fbig, fb, fs = font(26), font(16), font(14)
    rowh = cell + GAP
    W = PAD * 2 + LABELW + len(columns) * (cell + GAP)
    x0 = PAD + LABELW
    pages = [ids[k:k + per] for k in range(0, len(ids), per)] if per > 0 else [ids]
    written = []
    os.makedirs(outdir, exist_ok=True)
    for n, chunk in enumerate(pages, 1):
        sheet = Image.new('RGB', (W, PAD * 2 + HEAD + len(chunk) * rowh), BG)
        d = ImageDraw.Draw(sheet)
        for c, col in enumerate(columns):
            _head(d, x0 + c * (cell + GAP), PAD, cell, col.label)
        for r, i in enumerate(chunk):
            y = PAD + HEAD + r * rowh
            d.text((PAD, y + 2), i, font=fbig, fill=WHITE)
            name = _name_of(i, columns, reps)
            if name:
                d.text((PAD + 58, y + 12), name[:22], font=fs, fill=GREY)
            ty = y + 38
            for lab, rep in reps:
                if ty + 56 > y + rowh:
                    break
                row = rep.get(i)
                d.text((PAD, ty), lab[:28], font=fb, fill=WHITE)
                ty += 20
                if not row:
                    d.text((PAD, ty), 'no report row', font=fs, fill=GREY)
                    ty += 22
                    continue
                st = str(row.get('status', '?'))
                d.text((PAD, ty), st, font=fs, fill=WHITE if st == 'ok' else AMBER)
                d.text((PAD + 96, ty), f"{row.get('triangles', '?')} tri", font=fs, fill=GREY)
                ty += 18
                d.text((PAD, ty), f"sil {row.get('silhouette', '?')}  col {row.get('colour', '?')}", font=fs, fill=GREY)
                ty += 24
            for c, col in enumerate(columns):
                p = col.template.replace('{id}', i) if col.rendered else _find_picture(col, i)
                if not (p and os.path.isfile(p)):
                    problems.append(f'missing picture {i} / {col.label}')
                    p = None
                try:
                    im = _fit_cell(p, cell, col.kind == 'sprite')
                except OSError as e:
                    problems.append(f'unreadable picture {p} ({e})')
                    im = _fit_cell(None, cell, False)
                sheet.paste(im, (x0 + c * (cell + GAP), y))
        name = f'{out}-{n:02d}.png' if paged else out
        if not paged and len(pages) > 1:
            stem, ext = os.path.splitext(out)
            name = f'{stem}-{n:02d}{ext or ".png"}'
        sheet.save(name)
        written.append(name)
        print(f'{name}: {len(chunk)} rows, {len(columns)} columns')
    return written, problems


def finish(problems):
    """Prints the problems and returns the exit code."""
    for p in problems:
        print(p, file=sys.stderr)
    return 1 if problems else 0


def run(main):
    """Runs a tool's main(); a SheetError becomes its message on stderr and exit code 1."""
    try:
        sys.exit(main())
    except SheetError as e:
        sys.exit(f'{os.path.basename(sys.argv[0])}: {e}')
