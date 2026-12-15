"""Blender side shared by sprite_cam.py, blender_views.py and vox_views.py (imported by them, not run).
Environment read here: RM_RES (picture size of the framed views, default 480), RM_EXPOSURE (default 0.8),
RM_TEXTURE=1 (show the image texture of textured OBJs: nearest filter, clamp to edge)."""
import bpy, os, sys
from mathutils import Vector


def script_args(usage, least):
    """Arguments after `--`; exits with the usage when fewer than `least` are given."""
    argv = sys.argv[sys.argv.index('--') + 1:] if '--' in sys.argv else []
    if len(argv) < least:
        raise SystemExit('usage: ' + usage)
    return argv


def need_dir(path, what):
    if not os.path.isdir(path):
        raise SystemExit(f'{what} {path} does not exist')
    return path


def ids_arg(argv, k):
    """Optional comma list of ids at argv[k]; None = all."""
    return set(argv[k].split(',')) if len(argv) > k and argv[k] else None


def srgb_to_linear(c):
    return ((c + 0.055) / 1.055) ** 2.4 if c > 0.04045 else c / 12.92


def scene(light, colour_type, exposure=None):
    """Empty scene with a workbench setup and an orthographic camera; returns (scene, camera object)."""
    for o in list(bpy.data.objects):
        bpy.data.objects.remove(o, do_unlink=True)
    sc = bpy.context.scene
    sc.render.engine = 'BLENDER_WORKBENCH'
    sc.display.shading.light = light
    sc.display.shading.color_type = colour_type
    sc.display.shading.show_cavity = False
    sc.render.film_transparent = True
    sc.view_settings.view_transform = 'Standard'
    if exposure is not None:
        sc.view_settings.exposure = float(os.environ.get('RM_EXPOSURE', exposure))
    sc.render.resolution_x = sc.render.resolution_y = int(os.environ.get('RM_RES', '480'))
    sc.render.threads_mode = 'FIXED'
    sc.render.threads = 1
    cam = bpy.data.cameras.new('C')
    cam.type = 'ORTHO'
    co = bpy.data.objects.new('C', cam)
    sc.collection.objects.link(co)
    sc.camera = co
    return sc, co


def clear_models():
    for o in list(bpy.data.objects):
        if o.type != 'CAMERA':
            bpy.data.objects.remove(o, do_unlink=True)
    for block in (bpy.data.meshes, bpy.data.materials, bpy.data.images):
        for b in list(block):
            if b.users == 0:
                block.remove(b)


def import_obj(sc, path):
    """Imports a voximesh OBJ (Z up, front = -y) and sets the colours up. Returns the mesh objects.
    Flat: material colours (.mtl Kd is sRGB, the importer stores it as linear, so it is converted).
    With RM_TEXTURE=1 and an image texture in the materials: the texture, unfiltered and clamped."""
    clear_models()
    bpy.ops.wm.obj_import(filepath=path, forward_axis='Y', up_axis='Z')
    obs = [o for o in bpy.data.objects if o.type == 'MESH']
    if not obs:
        raise SystemExit(f'{path}: no mesh in the file')
    textured = False
    for o in obs:
        for m in o.data.materials:
            if not m:
                continue
            m.diffuse_color = (*[srgb_to_linear(c) for c in m.diffuse_color[:3]], 1.0)
            if m.use_nodes and os.environ.get('RM_TEXTURE') == '1':
                for n in m.node_tree.nodes:
                    if n.type == 'TEX_IMAGE' and n.image:
                        n.interpolation = 'Closest'
                        n.extension = 'EXTEND'
                        m.node_tree.nodes.active = n
                        textured = True
    sc.display.shading.color_type = 'TEXTURE' if textured else 'MATERIAL'
    return obs


def bounds(points):
    lo = Vector([min(p[i] for p in points) for i in range(3)])
    hi = Vector([max(p[i] for p in points) for i in range(3)])
    return (lo + hi) / 2, max((hi - lo).length, 1)


def object_bounds(obs):
    return bounds([o.matrix_world @ Vector(c) for o in obs for c in o.bound_box])


def render_view(sc, co, centre, size, direction, path, margin=1.05):
    """Orthographic picture of the box (centre, diagonal size) seen from `direction` (camera side)."""
    co.data.ortho_scale = size * margin
    co.location = centre + Vector(direction).normalized() * size * 3
    co.rotation_euler = (centre - co.location).to_track_quat('-Z', 'Y').to_euler()
    sc.render.filepath = path
    bpy.ops.render.render(write_still=True)


# view name -> direction from the model to the camera (front = the side the sprite camera sees, -y)
VIEWS = {'front': (0, -1, 0), 'q': (0.55, -1.0, 0.6), 'back': (-0.55, 1.0, 0.6),
         'side': (1, 0, 0.15), 'top': (-0.4, -0.5, 1.2)}
