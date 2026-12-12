//! Dense voxel grid built from a `VoxModel`.

use crate::vox::VoxModel;

/// `w` = size x, `d` = size y, `h` = size z. Cell value 0 = empty, otherwise the colour index.
pub struct Grid {
    pub w: usize,
    pub d: usize,
    pub h: usize,
    cells: Vec<u8>,
    palette: [[u8; 4]; 256],
}

impl Grid {
    pub fn from_model(m: &VoxModel) -> Grid {
        let (w, d, h) = (m.size[0] as usize, m.size[1] as usize, m.size[2] as usize);
        let mut cells = vec![0u8; w * d * h];
        for v in &m.voxels {
            let (x, y, z) = (v[0] as usize, v[1] as usize, v[2] as usize);
            if x < w && y < d && z < h {
                cells[x + w * (y + d * z)] = v[3];
            }
        }
        Grid { w, d, h, cells, palette: m.palette }
    }

    /// Empty grid with the given palette.
    pub fn new(w: usize, d: usize, h: usize, palette: [[u8; 4]; 256]) -> Grid {
        Grid { w, d, h, cells: vec![0u8; w * d * h], palette }
    }

    /// Sets the colour index at (x, y, z); out of range is ignored.
    pub fn set(&mut self, x: usize, y: usize, z: usize, ci: u8) {
        if x < self.w && y < self.d && z < self.h {
            self.cells[x + self.w * (y + self.d * z)] = ci;
        }
    }

    /// Colour index at (x, y, z); 0 = empty, also for anything out of range.
    pub fn get(&self, x: i32, y: i32, z: i32) -> u8 {
        if x < 0 || y < 0 || z < 0 {
            return 0;
        }
        let (x, y, z) = (x as usize, y as usize, z as usize);
        if x >= self.w || y >= self.d || z >= self.h {
            return 0;
        }
        self.cells[x + self.w * (y + self.d * z)]
    }

    /// RGB of colour index `ci` (`palette[ci - 1]`); index 0 gives black.
    pub fn colour(&self, ci: u8) -> [u8; 3] {
        if ci == 0 {
            return [0, 0, 0];
        }
        let c = self.palette[ci as usize - 1];
        [c[0], c[1], c[2]]
    }

    /// Number of filled cells.
    pub fn count(&self) -> usize {
        self.cells.iter().filter(|&&c| c != 0).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> VoxModel {
        let mut palette = [[0u8; 4]; 256];
        palette[0] = [10, 20, 30, 255];
        palette[1] = [40, 50, 60, 255];
        VoxModel { size: [3, 2, 4], voxels: vec![[0, 0, 0, 1], [2, 1, 3, 2]], palette, warnings: vec![] }
    }

    #[test]
    fn grid_get_out_of_range_is_empty() {
        let g = Grid::from_model(&model());
        assert_eq!(g.get(-1, 0, 0), 0);
        assert_eq!(g.get(g.w as i32, 0, 0), 0);
        assert_eq!(g.get(0, g.d as i32, 0), 0);
        assert_eq!(g.get(0, 0, g.h as i32), 0);
    }

    #[test]
    fn grid_contents_and_colour() {
        let g = Grid::from_model(&model());
        assert_eq!(g.count(), 2);
        assert_eq!(g.get(0, 0, 0), 1);
        assert_eq!(g.get(2, 1, 3), 2);
        assert_eq!(g.get(1, 1, 1), 0);
        assert_eq!(g.colour(1), [10, 20, 30]);
        assert_eq!(g.colour(2), [40, 50, 60]);
    }
}
