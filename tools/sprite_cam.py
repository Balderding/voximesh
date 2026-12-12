"""Sprite-camera render of uwr OBJs (same camera as uwr's proof_v2.py, identity placement).
  blender -b --factory-startup --python sprite_cam.py -- MODELDIR OUTDIR [ID,ID,...]
Writes OUTDIR/NNN-512.png. Reads the original sprite size from $VOXIMESH_UWR/data/sprites/objects (read-only)."""
import bpy, sys, os
argv = sys.argv[sys.argv.index('--') + 1:]
mdir, odir = argv[0], argv[1]
only = set(argv[2].split(',')) if len(argv) > 2 else None
os.makedirs(odir, exist_ok=True)
UWR = os.environ.get('VOXIMESH_UWR')
if not UWR:
    raise SystemExit('VOXIMESH_UWR is not set')
for o in list(bpy.data.objects):
    bpy.data.objects.remove(o, do_unlink=True)
sc = bpy.context.scene
sc.render.engine = 'BLENDER_WORKBENCH'
sc.display.shading.light = 'FLAT'
sc.display.shading.color_type = 'MATERIAL'
sc.display.shading.show_cavity = False
sc.render.film_transparent = True
sc.view_settings.view_transform = 'Standard'
sc.render.threads_mode = 'FIXED'
sc.render.threads = 1
cam = bpy.data.cameras.new('C'); cam.type = 'ORTHO'
co = bpy.data.objects.new('C', cam); sc.collection.objects.link(co); sc.camera = co
co.rotation_euler = (1.5707963, 0, 0)   # looks along +y, picture side is -y
def srgb(c): return ((c + 0.055) / 1.055) ** 2.4 if c > 0.04045 else c / 12.92
for f in sorted(os.listdir(mdir)):
    if not f.endswith('.obj') or (only and f[:3] not in only):
        continue
    iid = f[:3]
    for o in list(bpy.data.objects):
        if o.type != 'CAMERA':
            bpy.data.objects.remove(o, do_unlink=True)
    bpy.ops.wm.obj_import(filepath=os.path.join(mdir, f), forward_axis='Y', up_axis='Z')
    for o in bpy.data.objects:
        if o.type == 'MESH':
            for m in o.data.materials:
                if m:
                    m.diffuse_color = (*[srgb(c) for c in m.diffuse_color[:3]], 1.0)
    im = bpy.data.images.load(f'{UWR}/data/sprites/objects/{iid}.png', check_existing=False)
    OW, OH = im.size
    bpy.data.images.remove(im)
    sc.render.resolution_x, sc.render.resolution_y = 32 * OW, 32 * OH
    cam.ortho_scale = 2 * max(OW, OH, 16)
    co.location = (OW - 16, -50, 32 - OH) if (OW, OH) != (16, 16) else (0, -50, 16)
    sc.render.filepath = os.path.join(odir, f'{iid}-512.png')
    bpy.ops.render.render(write_still=True)
print('SPRITE_CAM_DONE')
