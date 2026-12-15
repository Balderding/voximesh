"""Comparison sheets of voximesh batch output folders: one row per item id, one labelled column per view.

  python compare.py OLD_BATCH NEW_BATCH OUT.png [--labels "Plan 2" "Plan 3"] [--textured]
      before/after: original sprite | OLD and NEW from the sprite camera | OLD and NEW 3/4 front
  python compare.py OUT.png --voxels BATCH
      stage 0 voxels (BATCH holds <id>.stage0.vox from `voximesh --voxels`) as coloured cubes:
      original sprite | 3/4 front | side (depth) | from above
  python compare.py OUT.png --col "LABEL=KIND:PATH" [--col ...]
      free columns, left to right, each with its label above it. With OLD NEW or --voxels the --col
      columns are added on the right. Kinds (see sheetlib.py): sprite, pic, cam, front, q, back, side, top,
      the same with -tex (textured), vox-q, vox-side, vox-top, vox-front, vox-back.
      Example: --col "Flat=q:work/flat32" --col "Textured=q-tex:work/tex32" --col "Voxels=vox-q:work/vox32"

Options: --sprites DIR (original pictures <id>*.png; default $VOXIMESH_SPRITES; without it there is no
original column), --ids 004,060 (default: the ids every 3D column has), --report LABEL=BATCH (report.json
rows shown in the row label; default: every batch folder of a 3D column), --per N (rows per page, writes
OUT-01.png ...), --cell PX (default 240), --jobs N (Blender processes, default 2, at most 4, 2 threads each),
--work DIR (renders; default compare-work/ beside OUT.png), --blender EXE (default $VOXIMESH_BLENDER).
With $VOXIMESH_UWR set, the sprite camera reads the original's size from the game folder (read only).
Exit code 1 and the reason on stderr when Blender, a folder or a picture is missing. Everything runs hidden."""
import argparse, os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import sheetlib
from sheetlib import Column, SheetError


def parse_args(argv):
    ap = argparse.ArgumentParser(prog='compare.py', description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('paths', nargs='+', metavar='PATH', help='OLD_BATCH NEW_BATCH OUT.png, or just OUT.png')
    ap.add_argument('--labels', nargs=2, default=['Old', 'New'], metavar=('OLD', 'NEW'))
    ap.add_argument('--textured', action='store_true', help='show the textures of textured OBJs')
    ap.add_argument('--voxels', metavar='BATCH')
    ap.add_argument('--col', action='append', default=[], metavar='LABEL=KIND:PATH')
    ap.add_argument('--sprites', metavar='DIR')
    ap.add_argument('--ids')
    ap.add_argument('--report', action='append', default=[], metavar='LABEL=BATCH')
    ap.add_argument('--per', type=int, default=0)
    ap.add_argument('--cell', type=int, default=240)
    ap.add_argument('--jobs', type=int, default=2)
    ap.add_argument('--work', metavar='DIR')
    ap.add_argument('--blender', metavar='EXE')
    return ap.parse_args(argv)


def columns_of(a):
    """The column list and the report list (or None) the arguments ask for."""
    if len(a.paths) == 3:
        old, new = (sheetlib.need_dir(p, 'batch folder') for p in a.paths[:2])
    elif len(a.paths) == 1:
        old = new = None
        if not (a.col or a.voxels):
            raise SheetError('with only OUT.png give --col or --voxels (or give OLD_BATCH NEW_BATCH OUT.png)')
    else:
        raise SheetError('give OLD_BATCH NEW_BATCH OUT.png, or OUT.png with --col / --voxels')
    cols, reports = [], None
    sprites = a.sprites or os.environ.get('VOXIMESH_SPRITES')
    if sprites:
        cols.append(Column('Original sprite', 'sprite', sheetlib.need_dir(sprites, 'sprite folder')))
    elif old or a.voxels:
        print('note: no --sprites folder and VOXIMESH_SPRITES is not set: no original sprite column', file=sys.stderr)
    if old:
        t = '-tex' if a.textured else ''
        cols += [Column(f'{a.labels[0]} sprite camera', 'cam' + t, old), Column(f'{a.labels[1]} sprite camera', 'cam' + t, new),
                 Column(f'{a.labels[0]} 3/4 front', 'q' + t, old), Column(f'{a.labels[1]} 3/4 front', 'q' + t, new)]
        reports = [(a.labels[0], old), (a.labels[1], new)]
    if a.voxels:
        v = sheetlib.need_dir(a.voxels, 'voxel folder')
        cols += [Column('Voxels 3/4 front', 'vox-q', v), Column('Voxels side (depth)', 'vox-side', v),
                 Column('Voxels from above', 'vox-top', v)]
        if reports is not None:
            reports.append(('Voxels', v))
    cols += [sheetlib.parse_column(s) for s in a.col]
    if a.report:
        reports = []
        for s in a.report:
            label, eq, path = s.partition('=')
            if not (eq and label.strip()):
                raise SheetError(f'bad --report "{s}": write it as LABEL=BATCH')
            reports.append((label.strip(), sheetlib.need_dir(path.strip(), 'report folder')))
    return cols, reports


def main(argv=None):
    a = parse_args(argv)
    cols, reports = columns_of(a)
    ids = [i for i in a.ids.split(',') if i] if a.ids else None
    _, problems = sheetlib.build_sheets(cols, a.paths[-1], ids=ids, work=a.work, jobs=a.jobs, reports=reports,
                                        per=a.per, cell=a.cell, blender=a.blender)
    return sheetlib.finish(problems)


if __name__ == '__main__':
    sheetlib.run(main)
