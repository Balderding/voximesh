"""Sprite-camera render of uwr-target OBJs (same camera as uwr's proof_v2.py, identity placement).
  blender -b --factory-startup --python-exit-code 1 --python sprite_cam.py -- MODELDIR OUTDIR [ID,ID,...]
Writes OUTDIR/NNN-512.png: the 32 x 32 unit frame of the in-game picture (x -16..16, z 0..32), flat light.
When VOXIMESH_UWR is set and holds data/sprites/objects/NNN.png, a sprite that is not 16x16 gets uwr's
frame for its size (read only); otherwise the square frame is used.
Environment: RM_TEXTURE=1 (textured OBJs show their texture, nearest)."""
import os, sys
import bpy
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import bl_common as bc

argv = bc.script_args('sprite_cam.py -- MODELDIR OUTDIR [ID,ID,...]', 2)
mdir, odir = bc.need_dir(argv[0], 'model folder'), argv[1]
only = bc.ids_arg(argv, 2)
os.makedirs(odir, exist_ok=True)
UWR = (os.environ.get('VOXIMESH_UWR') or '').rstrip('/\\')
sc, co = bc.scene('FLAT', 'MATERIAL')
co.rotation_euler = (1.5707963, 0, 0)   # looks along +y, picture side is -y


def sprite_size(iid):
    p = f'{UWR}/data/sprites/objects/{iid}.png' if UWR else ''
    if not (p and os.path.isfile(p)):
        return 16, 16
    im = bpy.data.images.load(p, check_existing=False)
    size = tuple(im.size)
    bpy.data.images.remove(im)
    return size if size[0] > 0 and size[1] > 0 else (16, 16)


done = 0
for f in sorted(os.listdir(mdir)):
    if not f.endswith('.obj') or (only and f[:3] not in only):
        continue
    iid = f[:3]
    bc.import_obj(sc, os.path.join(mdir, f))
    OW, OH = sprite_size(iid)
    sc.render.resolution_x, sc.render.resolution_y = 32 * OW, 32 * OH
    co.data.ortho_scale = 2 * max(OW, OH, 16)
    co.location = (OW - 16, -50, 32 - OH) if (OW, OH) != (16, 16) else (0, -50, 16)
    sc.render.filepath = os.path.join(odir, f'{iid}-512.png')
    bpy.ops.render.render(write_still=True)
    done += 1
if not done:
    raise SystemExit(f'no matching .obj in {mdir}')
print('SPRITE_CAM_DONE', done)
