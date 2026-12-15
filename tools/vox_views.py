"""Views of stage 0 voxel files (`voximesh --voxels` writes <name>.stage0.vox) as coloured cubes.
  blender -b --factory-startup --python-exit-code 1 --python vox_views.py -- VOXDIR OUTDIR [ID,ID,...] [VIEWS]
Writes OUTDIR/<id>-vox-<view>.png (id = first 3 characters of the file name). VIEWS is a comma list of
q (3/4 front), side (depth), top (from above), front, back; default q,side,top.
Every voxel keeps its palette colour; only faces on the outside are built.
Environment: RM_RES (default 480), RM_EXPOSURE (default 0)."""
import os, sys, struct
import bpy
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import bl_common as bc

SUFFIX = '.stage0.vox'


def read_vox(path):
    """(size, [(x, y, z, colour index)], palette of 256 (r, g, b, a) or None) of the first model."""
    with open(path, 'rb') as f:
        d = f.read()
    if d[:4] != b'VOX ':
        raise SystemExit(f'{path}: not a .vox file')
    i, size, vox, pal = 8, None, None, None
    while i + 12 <= len(d):
        cid = d[i:i + 4]
        n, m = struct.unpack('<ii', d[i + 4:i + 12])
        if n < 0 or m < 0 or i + 12 + n > len(d):
            raise SystemExit(f'{path}: broken chunk at byte {i}')
        b = d[i + 12:i + 12 + n]
        if cid == b'SIZE' and size is None:
            size = struct.unpack('<iii', b[:12])
        elif cid == b'XYZI' and vox is None:
            c = struct.unpack('<i', b[:4])[0]
            if c < 0 or 4 + 4 * c > n:
                raise SystemExit(f'{path}: broken voxel list')
            vox = [tuple(b[4 + 4 * k:8 + 4 * k]) for k in range(c)]
        elif cid == b'RGBA' and n >= 1024:
            pal = [tuple(b[4 * k:4 * k + 4]) for k in range(256)]
        i += 12 if cid == b'MAIN' else 12 + n + m
    if not vox:
        raise SystemExit(f'{path}: no voxels')
    return size, vox, pal


# outward direction -> the four corners of that cube face (counter-clockwise seen from outside)
FACES = [((1, 0, 0), [(1, 0, 0), (1, 1, 0), (1, 1, 1), (1, 0, 1)]), ((-1, 0, 0), [(0, 0, 0), (0, 0, 1), (0, 1, 1), (0, 1, 0)]),
         ((0, 1, 0), [(0, 1, 0), (0, 1, 1), (1, 1, 1), (1, 1, 0)]), ((0, -1, 0), [(0, 0, 0), (1, 0, 0), (1, 0, 1), (0, 0, 1)]),
         ((0, 0, 1), [(0, 0, 1), (1, 0, 1), (1, 1, 1), (0, 1, 1)]), ((0, 0, -1), [(0, 0, 0), (0, 1, 0), (1, 1, 0), (1, 0, 0)])]


def build(name, vox, pal):
    occ = {(x, y, z): ci for x, y, z, ci in vox}
    lin = [bc.srgb_to_linear(k / 255) for k in range(256)]
    verts, faces, cols = [], [], []
    for (x, y, z), ci in occ.items():
        if pal and ci >= 1:
            r, g, b, _ = pal[ci - 1]
            c = (lin[r], lin[g], lin[b], 1.0)
        else:
            c = (0.5, 0.5, 0.5, 1.0)
        for (dx, dy, dz), q in FACES:
            if (x + dx, y + dy, z + dz) in occ:
                continue
            k = len(verts)
            verts += [(x + u, y + v, z + w) for u, v, w in q]
            faces.append((k, k + 1, k + 2, k + 3))
            cols.extend(c * 4)
    me = bpy.data.meshes.new(name)
    me.from_pydata(verts, [], faces)
    at = me.color_attributes.new('Col', 'FLOAT_COLOR', 'CORNER')
    at.data.foreach_set('color', cols)   # from_pydata keeps the corners in face order
    ob = bpy.data.objects.new(name, me)
    bpy.context.scene.collection.objects.link(ob)
    return bc.bounds(verts)


argv = bc.script_args('vox_views.py -- VOXDIR OUTDIR [ID,ID,...] [VIEWS]', 2)
vdir, odir = bc.need_dir(argv[0], 'voxel folder'), argv[1]
only = bc.ids_arg(argv, 2)
views = argv[3].split(',') if len(argv) > 3 and argv[3] else ['q', 'side', 'top']
for v in views:
    if v not in bc.VIEWS:
        raise SystemExit(f'unknown view {v} (known: {", ".join(bc.VIEWS)})')
os.makedirs(odir, exist_ok=True)
sc, co = bc.scene('STUDIO', 'VERTEX', exposure='0')
done = 0
for f in sorted(os.listdir(vdir)):
    if not f.endswith(SUFFIX) or (only and f[:3] not in only):
        continue
    bc.clear_models()
    size, vox, pal = read_vox(os.path.join(vdir, f))
    ctr, diag = build(f[:3], vox, pal)
    for v in views:
        bc.render_view(sc, co, ctr, diag, bc.VIEWS[v], os.path.join(odir, f'{f[:3]}-vox-{v}.png'), margin=1.02)
    print('VOX', f, size, len(vox), 'voxels')
    done += 1
if not done:
    raise SystemExit(f'no matching *{SUFFIX} in {vdir}')
print('VOX_VIEWS_DONE', done)
