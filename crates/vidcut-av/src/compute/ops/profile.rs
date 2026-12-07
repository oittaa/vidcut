use crate::compute::Gpu;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CoopTile {
    pub(super) tile: u32,
    pub(super) sg_n: u32,
    pub(super) tiles_m: u32,
    pub(super) tiles_n: u32,
    pub(super) bk_tiles: u32,
    pub(super) sc_slots: u32,
}

impl CoopTile {
    pub(super) fn wide(tile: u32) -> Self {
        Self {
            tile,
            sg_n: 2,
            tiles_m: 2,
            tiles_n: 4,
            bk_tiles: 2,
            sc_slots: 8,
        }
    }

    pub(super) fn for_conv(tile: u32, cout: u32, bk_tiles: u32) -> (usize, Self) {
        match (tile, cout) {
            (16, c) if c <= 32 => (
                2,
                Self {
                    tile: 16,
                    sg_n: 1,
                    tiles_m: 1,
                    tiles_n: 2,
                    bk_tiles,
                    sc_slots: 8,
                },
            ),
            (16, c) if c <= 64 => (
                1,
                Self {
                    tile: 16,
                    sg_n: 2,
                    tiles_m: 2,
                    tiles_n: 2,
                    bk_tiles,
                    sc_slots: 8,
                },
            ),
            _ => (
                0,
                Self {
                    bk_tiles,
                    ..Self::wide(tile)
                },
            ),
        }
    }

    pub(super) fn for_wino(tile: u32, t: u32, cout: u32) -> (usize, Self) {
        match (tile, cout) {
            (16, c) if c <= 32 => (
                2,
                Self {
                    tile: 16,
                    sg_n: 1,
                    tiles_m: 1,
                    tiles_n: 2,
                    bk_tiles: 2,
                    sc_slots: 8,
                },
            ),
            (16, c) if c <= 64 || t <= 512 => (
                1,
                Self {
                    tile: 16,
                    sg_n: 2,
                    tiles_m: 1,
                    tiles_n: 2,
                    bk_tiles: 2,
                    sc_slots: 8,
                },
            ),
            _ => (0, Self::wide(tile)),
        }
    }

    pub(super) fn bm(self) -> u32 {
        (8 / self.sg_n) * self.tiles_m * self.tile
    }

    pub(super) fn bn(self) -> u32 {
        self.sg_n * self.tiles_n * self.tile
    }

    pub(super) fn bk(self) -> u32 {
        self.bk_tiles * self.tile
    }

    pub(super) fn shared_bytes(self) -> u32 {
        (self.bm() * (self.bk() + 8) + self.bk() * (self.bn() + 8)) * 2
            + self.sc_slots * self.tile * self.tile * 4
    }
}

pub(super) fn conv_coop_shared(tile: u32) -> u32 {
    CoopTile::wide(tile).shared_bytes()
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Profile {
    pub(super) coop_tile: Option<u32>,
    pub(super) subgroup: bool,
    pub(super) vec4: bool,
}

impl Profile {
    pub(super) fn detect(gpu: &Gpu, allow_coop: bool, allow_vec4: bool) -> Self {
        Self {
            coop_tile: allow_coop
                .then(|| gpu.coop_tile())
                .flatten()
                .filter(|&t| gpu.shared_bytes() >= conv_coop_shared(t)),
            subgroup: gpu.subgroup(),
            vec4: allow_vec4,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CoopTile, conv_coop_shared};

    #[test]
    fn coop16_wide_shared_bytes() {
        assert_eq!(conv_coop_shared(16), 27_136);
    }

    #[test]
    fn coop8_wide_shared_bytes() {
        assert_eq!(conv_coop_shared(8), 7_424);
    }

    #[test]
    fn coop16_narrow_selects_smaller_bn() {
        assert_eq!(
            (
                CoopTile::for_conv(16, 32, 2).1.bn(),
                CoopTile::for_conv(16, 64, 2).1.bn(),
                CoopTile::for_conv(16, 128, 2).1.bn(),
                CoopTile::for_conv(16, 32, 1).1.bk(),
            ),
            (32, 64, 128, 16)
        );
    }

    #[test]
    fn coop16_wino_selects_tile_for_size() {
        assert_eq!(
            (
                CoopTile::for_wino(16, 120, 32).1.bn(),
                CoopTile::for_wino(16, 120, 512).1.bm(),
                CoopTile::for_wino(16, 1600, 128).1.bm(),
            ),
            (32, 64, 128)
        );
    }
}
