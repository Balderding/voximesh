"""Framed views of voximesh OBJs (Z up, front = from -y), uwr or Blender target.
  blender -b --factory-startup --python-exit-code 1 --python blender_views.py -- MODELDIR OUTDIR [ID,ID,...] [VIEWS]
Writes OUTDIR/<id>-<view>.png (id = first 3 characters of the file name). VIEWS is a comma list of
front, q (3/4 front), back (3/4 back), side, top; default front,q.
Environment: RM_RES (default 480), RM_EXPOSURE (default 0.8), RM_TEXTURE=1 (textured OBJs show their texture)."""
import os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import bl_common as bc

argv = bc.script_args('blender_views.py -- MODELDIR OUTDIR [ID,ID,...] [VIEWS]', 2)
mdir, odir = bc.need_dir(argv[0], 'model folder'), argv[1]
only = bc.ids_arg(argv, 2)
views = argv[3].split(',') if len(argv) > 3 and argv[3] else ['front', 'q']
for v in views:
    if v not in bc.VIEWS:
        raise SystemExit(f'unknown view {v} (known: {", ".join(bc.VIEWS)})')
os.makedirs(odir, exist_ok=True)
sc, co = bc.scene('STUDIO', 'MATERIAL', exposure='0.8')
done = 0
for f in sorted(os.listdir(mdir)):
    if not f.endswith('.obj') or (only and f[:3] not in only):
        continue
    obs = bc.import_obj(sc, os.path.join(mdir, f))
    ctr, size = bc.object_bounds(obs)
    for v in views:
        bc.render_view(sc, co, ctr, size, bc.VIEWS[v], os.path.join(odir, f'{f[:3]}-{v}.png'))
    done += 1
if not done:
    raise SystemExit(f'no matching .obj in {mdir}')
print('BLENDER_VIEWS_DONE', done)
