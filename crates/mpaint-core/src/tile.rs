//! Tile geometry. Every layer is stored as square tiles that exist only where
//! something has been painted.

use crate::geom::Rect;

/// Width and height of one tile in pixels.
pub const TILE_SIZE: u32 = 256;

/// The position of a tile in the tile grid (not in pixels).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileCoord {
    pub x: i32,
    pub y: i32,
}

impl TileCoord {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }

    /// The tile's area in canvas pixels.
    pub fn rect(self) -> Rect {
        let s = TILE_SIZE as f32;
        Rect::new(
            self.x as f32 * s,
            self.y as f32 * s,
            (self.x + 1) as f32 * s,
            (self.y + 1) as f32 * s,
        )
    }

    /// Top-left pixel of the tile.
    pub fn origin(self) -> (i64, i64) {
        (
            i64::from(self.x) * i64::from(TILE_SIZE),
            i64::from(self.y) * i64::from(TILE_SIZE),
        )
    }

    /// Every tile that `rect` touches, row by row. Empty when `rect` is empty.
    pub fn covering(rect: &Rect) -> impl Iterator<Item = TileCoord> + use<> {
        let s = TILE_SIZE as f32;
        let (x0, y0, x1, y1) = if rect.is_empty() {
            (0, 0, -1, -1)
        } else {
            (
                (rect.min.x / s).floor() as i32,
                (rect.min.y / s).floor() as i32,
                ((rect.max.x / s).ceil() as i32) - 1,
                ((rect.max.y / s).ceil() as i32) - 1,
            )
        };
        (y0..=y1).flat_map(move |y| (x0..=x1).map(move |x| TileCoord::new(x, y)))
    }

    /// Number of tiles needed across and down to cover a canvas.
    pub fn grid_size(width: u32, height: u32) -> (u32, u32) {
        (width.div_ceil(TILE_SIZE), height.div_ceil(TILE_SIZE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covering_spans_tile_edges() {
        let tiles: Vec<_> = TileCoord::covering(&Rect::new(250.0, 10.0, 260.0, 20.0)).collect();
        assert_eq!(tiles, vec![TileCoord::new(0, 0), TileCoord::new(1, 0)]);
    }

    #[test]
    fn covering_negative_coordinates() {
        let tiles: Vec<_> = TileCoord::covering(&Rect::new(-5.0, -5.0, 5.0, 5.0)).collect();
        assert_eq!(tiles.len(), 4);
        assert!(tiles.contains(&TileCoord::new(-1, -1)));
    }

    #[test]
    fn covering_exact_tile() {
        let tiles: Vec<_> = TileCoord::covering(&TileCoord::new(2, 3).rect()).collect();
        assert_eq!(tiles, vec![TileCoord::new(2, 3)]);
    }

    #[test]
    fn empty_rect_covers_nothing() {
        assert_eq!(TileCoord::covering(&Rect::EMPTY).count(), 0);
    }

    #[test]
    fn grid_size_rounds_up() {
        assert_eq!(TileCoord::grid_size(2048, 2049), (8, 9));
    }
}
