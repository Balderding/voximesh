"""Review sheets of a voximesh uwr batch output folder, 24 items a page.
  python sheet.py BATCHDIR OUTPREFIX [--per 24] [--jobs 2] [--textured] [--sprites DIR] [--pics DIR] [--work DIR]
Writes OUTPREFIX-01.png, -02.png ... with five labelled columns:
  original | in-game picture | 3D from the sprite camera | 3D 3/4 front | 3D 3/4 back
Pictures are <id>*.png. Originals: --sprites, else $VOXIMESH_UWR/data/sprites/objects, else $VOXIMESH_SPRITES.
In-game pictures: --pics, else $VOXIMESH_UWR/data/newsprites3d/objects; an item without one shows its original.
Needs $VOXIMESH_BLENDER (or --blender). Nothing is written beside BATCHDIR or into the game folder: the
renders go to --work (default sheet-work/ beside the sheets). Everything runs hidden."""
import argparse, os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import sheetlib
from sheetlib import Column, SheetError


def picture_folders(a):
    """(original folders, in-game folders) from the arguments and the environment."""
    uwr = (os.environ.get('VOXIMESH_UWR') or '').rstrip('/\\')
    if uwr and not os.path.isdir(uwr):
        raise SheetError(f'VOXIMESH_UWR folder {uwr} does not exist')
    orig = a.sprites or (os.path.join(uwr, 'data', 'sprites', 'objects') if uwr else os.environ.get('VOXIMESH_SPRITES'))
    if not orig:
        raise SheetError('no original pictures: pass --sprites DIR, or set VOXIMESH_UWR (the game folder) '
                         'or VOXIMESH_SPRITES')
    orig = sheetlib.need_dir(orig, 'sprite folder')
    pics = a.pics or (os.path.join(uwr, 'data', 'newsprites3d', 'objects') if uwr else None)
    if pics:
        pics = sheetlib.need_dir(pics, 'in-game picture folder')
    return orig, pics


def main(argv=None):
    ap = argparse.ArgumentParser(prog='sheet.py', description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('batch')
    ap.add_argument('out')
    ap.add_argument('--per', type=int, default=24)
    ap.add_argument('--jobs', type=int, default=2)
    ap.add_argument('--textured', action='store_true')
    ap.add_argument('--sprites', metavar='DIR')
    ap.add_argument('--pics', metavar='DIR')
    ap.add_argument('--work', metavar='DIR')
    ap.add_argument('--blender', metavar='EXE')
    a = ap.parse_args(argv)
    batch = sheetlib.need_dir(a.batch, 'batch folder')
    if a.per < 1:
        raise SheetError('--per needs a positive number')
    orig, pics = picture_folders(a)
    t = '-tex' if a.textured else ''
    cols = [Column('original', 'sprite', orig),
            Column('in-game picture', 'sprite', f'{pics};{orig}' if pics else orig),
            Column('3D from sprite camera', 'cam' + t, batch),
            Column('3D 3/4 front', 'q' + t, batch),
            Column('3D 3/4 back', 'back' + t, batch)]
    work = a.work or os.path.join(os.path.dirname(os.path.abspath(a.out)), 'sheet-work')
    _, problems = sheetlib.build_sheets(cols, a.out, work=work, jobs=a.jobs, per=a.per, blender=a.blender, paged=True)
    return sheetlib.finish(problems)


if __name__ == '__main__':
    sheetlib.run(main)
