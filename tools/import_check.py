"""Blender headless import check: imports OBJs and glbs and prints, per file, object, face and triangle
counts, the number of image textures the materials use with their filters (Closest = nearest; 0 and [] for
untextured files) and the number of UV layers.
  blender -b --factory-startup -t 2 --python-exit-code 1 --python import_check.py -- FILE [FILE...]
One `IMPORT ...` line per file that imports, one `FAILED <file>: <reason>` line per file that does not
(missing, not .obj/.glb, import error, no mesh). Ends with `IMPORT_CHECK_DONE ok N failed M`; with
--python-exit-code 1 Blender exits 1 when a file failed."""
import bpy, os, sys


def check(p):
    for o in list(bpy.data.objects):
        bpy.data.objects.remove(o, do_unlink=True)
    if not os.path.isfile(p):
        raise ValueError('no such file')
    ext = os.path.splitext(p)[1].lower()
    if ext == '.glb':
        bpy.ops.import_scene.gltf(filepath=p)
    elif ext == '.obj':
        bpy.ops.wm.obj_import(filepath=p)
    else:
        raise ValueError('not an .obj or .glb file')
    ms = [o for o in bpy.data.objects if o.type == 'MESH']
    if not ms:
        raise ValueError('no mesh in the file')
    nodes = [n for o in ms for m in o.data.materials if m and m.use_nodes
             for n in m.node_tree.nodes if n.type == 'TEX_IMAGE' and n.image]
    print('IMPORT', p, 'objects', len(ms), 'faces', sum(len(o.data.polygons) for o in ms),
          'tris', sum(len(q.vertices) - 2 for o in ms for q in o.data.polygons),
          'textures', len({n.image.name for n in nodes}),
          'filters', sorted({n.interpolation for n in nodes}),
          'uv', sum(len(o.data.uv_layers) for o in ms))


files = sys.argv[sys.argv.index('--') + 1:] if '--' in sys.argv else []
if not files:
    raise SystemExit('usage: blender -b --factory-startup --python import_check.py -- FILE [FILE...]')
failed = 0
for p in files:
    try:
        check(p)
    except Exception as e:   # one bad file must not hide the others
        failed += 1
        print(f'FAILED {p}: {e}')
print('IMPORT_CHECK_DONE ok', len(files) - failed, 'failed', failed)
if failed:
    raise SystemExit(1)
