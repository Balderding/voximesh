"""Review sheets of a voximesh Blender-target batch output folder, 12 items a page.
  python blender_sheet.py BATCHDIR OUTPREFIX [--per 12] [--jobs 2] [--textured] [--sprites DIR] [--work DIR]
Writes OUTPREFIX-01.png, -02.png ... with three labelled columns: original sprite | 3D front | 3D 3/4.
Originals (<id>*.png): --sprites, else $VOXIMESH_UWR/data/sprites/objects, else $VOXIMESH_SPRITES.
Needs $VOXIMESH_BLENDER (or --blender). The renders go to --work (default sheet-work/ beside the sheets).
Everything runs hidden."""
import argparse, os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import sheetlib
from sheetlib import Column, SheetError


def main(argv=None):
    ap = argparse.ArgumentParser(prog='blender_sheet.py', description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('batch')
    ap.add_argument('out')
    ap.add_argument('--per', type=int, default=12)
    ap.add_argument('--jobs', type=int, default=2)
    ap.add_argument('--textured', action='store_true')
    ap.add_argument('--sprites', metavar='DIR')
    ap.add_argument('--work', metavar='DIR')
    ap.add_argument('--blender', metavar='EXE')
    a = ap.parse_args(argv)
    batch = sheetlib.need_dir(a.batch, 'batch folder')
    if a.per < 1:
        raise SheetError('--per needs a positive number')
    uwr = (os.environ.get('VOXIMESH_UWR') or '').rstrip('/\\')
    orig = a.sprites or (os.path.join(uwr, 'data', 'sprites', 'objects') if uwr else os.environ.get('VOXIMESH_SPRITES'))
    if not orig:
        raise SheetError('no original pictures: pass --sprites DIR, or set VOXIMESH_UWR (the game folder) '
                         'or VOXIMESH_SPRITES')
    t = '-tex' if a.textured else ''
    cols = [Column('original sprite', 'sprite', sheetlib.need_dir(orig, 'sprite folder')),
            Column('3D front', 'front' + t, batch),
            Column('3D 3/4', 'q' + t, batch)]
    work = a.work or os.path.join(os.path.dirname(os.path.abspath(a.out)), 'sheet-work')
    _, problems = sheetlib.build_sheets(cols, a.out, work=work, jobs=a.jobs, per=a.per, cell=360, blender=a.blender,
                                        paged=True)
    return sheetlib.finish(problems)


if __name__ == '__main__':
    sheetlib.run(main)
