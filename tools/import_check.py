"""Blender headless import check: imports OBJs and glbs, prints object and face counts and the number of
image textures the materials use (with their filter, Closest = nearest; 0 for untextured files).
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
          'tris', sum(len(o.data.loop_triangles) or sum(len(q.vertices) - 2 for q in o.data.polygons) for o in ms),
          'textures', len({n.image.name for o in ms for m in o.data.materials if m and m.use_nodes
                           for n in m.node_tree.nodes if n.type == 'TEX_IMAGE' and n.image}),
          'filters', sorted({n.interpolation for o in ms for m in o.data.materials if m and m.use_nodes
                             for n in m.node_tree.nodes if n.type == 'TEX_IMAGE' and n.image}),
          'uv', sum(len(o.data.uv_layers) for o in ms))
