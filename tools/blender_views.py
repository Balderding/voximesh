"""Front and 3/4 views of Blender-target OBJs (Z up, front = from -y).
  blender -b --factory-startup --python blender_views.py -- MODELDIR OUTDIR [ID,ID,...]
Writes OUTDIR/<id>-front.png and <id>-q.png (id = first 3 characters of the file name)."""
import bpy, sys, os
from mathutils import Vector
argv = sys.argv[sys.argv.index('--') + 1:]
mdir, odir = argv[0], argv[1]
only = set(argv[2].split(',')) if len(argv) > 2 else None
os.makedirs(odir, exist_ok=True)
for o in list(bpy.data.objects):
    bpy.data.objects.remove(o, do_unlink=True)
sc = bpy.context.scene
sc.render.engine = 'BLENDER_WORKBENCH'
sc.display.shading.light = 'STUDIO'
sc.display.shading.color_type = 'MATERIAL'
sc.display.shading.show_cavity = False
sc.render.film_transparent = True
sc.view_settings.view_transform = 'Standard'
sc.view_settings.exposure = 0.8
sc.render.resolution_x = sc.render.resolution_y = 480
sc.render.threads_mode = 'FIXED'; sc.render.threads = 1
cam = bpy.data.cameras.new('C'); cam.type = 'ORTHO'
co = bpy.data.objects.new('C', cam); sc.collection.objects.link(co); sc.camera = co
def srgb(c): return ((c + 0.055) / 1.055) ** 2.4 if c > 0.04045 else c / 12.92
for f in sorted(os.listdir(mdir)):
    if not f.endswith('.obj') or (only and f[:3] not in only):
        continue
    for o in list(bpy.data.objects):
        if o.type != 'CAMERA':
            bpy.data.objects.remove(o, do_unlink=True)
    bpy.ops.wm.obj_import(filepath=os.path.join(mdir, f), forward_axis='Y', up_axis='Z')
    obs = [o for o in bpy.data.objects if o.type == 'MESH']
    for o in obs:
        for m in o.data.materials:
            if m:
                m.diffuse_color = (*[srgb(c) for c in m.diffuse_color[:3]], 1.0)
    pts = [o.matrix_world @ Vector(c) for o in obs for c in o.bound_box]
    lo = Vector([min(p[i] for p in pts) for i in range(3)]); hi = Vector([max(p[i] for p in pts) for i in range(3)])
    ctr, size = (lo + hi) / 2, max((hi - lo).length, 1)
    cam.ortho_scale = size * 1.05
    for tag, d in (('front', Vector((0, -1, 0))), ('q', Vector((0.55, -1.0, 0.6)))):
        co.location = ctr + d.normalized() * size * 3
        co.rotation_euler = (ctr - co.location).to_track_quat('-Z', 'Y').to_euler()
        sc.render.filepath = os.path.join(odir, f'{f[:3]}-{tag}.png')
        bpy.ops.render.render(write_still=True)
print('BLENDER_VIEWS_DONE')
