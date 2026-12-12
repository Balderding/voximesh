"""Blender headless import check: imports OBJs and glbs, prints object and face counts.
  blender -b --factory-startup -t 6 --python import_check.py -- FILE [FILE...]"""
import bpy, sys
for p in sys.argv[sys.argv.index('--') + 1:]:
    for o in list(bpy.data.objects):
        bpy.data.objects.remove(o, do_unlink=True)
    if p.endswith('.glb'):
        bpy.ops.import_scene.gltf(filepath=p)
    else:
        bpy.ops.wm.obj_import(filepath=p)
    ms = [o for o in bpy.data.objects if o.type == 'MESH']
    print('IMPORT', p, 'objects', len(ms), 'faces', sum(len(o.data.polygons) for o in ms),
          'tris', sum(len(o.data.loop_triangles) or sum(len(q.vertices) - 2 for q in o.data.polygons) for o in ms))
