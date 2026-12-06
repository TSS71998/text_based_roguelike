use super::{heights, Theme};
use crate::engine::RGB;
use crate::Map;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
pub struct Atmosphere{
    pub fog: [u8; 3],
    pub sky: Option<([u8; 3], [u8; 3])>,
    pub fade_distance: f32,
    pub ambient: [u8; 3]
}

const SKY_TOP: [u8; 3] = [3, 5, 20];
const SKY_HORIZON: [u8; 3] = [26, 33, 71];

impl Atmosphere {
    pub fn for_theme(theme: Theme) -> Atmosphere {
        match theme {
            Theme::Town | Theme::Forest => Atmosphere { fog: SKY_HORIZON, sky: Some((SKY_TOP, SKY_HORIZON)), fade_distance: 22.0, ambient: [255, 255, 255] },
            Theme::Cavern => Atmosphere { fog: [15, 23, 31], sky: None, fade_distance: 14.0, ambient: [170, 170, 255] },
            Theme::Dungeon => Atmosphere { fog: [23, 17, 11], sky: None, fade_distance: 14.0, ambient: [255, 235, 205] },
        }
    }
}

impl Default for Atmosphere {
    fn default() -> Self {
        Atmosphere::for_theme(Theme::Dungeon)
    }
}

const FALLBACK_AMBIENT: RGB = RGB::from_f32(0.04, 0.04, 0.06);

impl Map {
    pub fn ambient_light(&self, idx: usize) -> RGB {
        match self.ambient.get(idx) {
            Some(&level) => {
                let k = level as f32 / (255.0 * 255.0);
                let [r, g, b] = self.atmosphere.ambient;
                RGB::from_f32(r as f32 * k, g as f32 * k, b as f32 * k)
            }
            None => FALLBACK_AMBIENT
        }
    }
}

pub fn ambient_levels(map: &Map, theme: Theme) -> Vec<u8> {
    let n = map.tiles.len();
    match theme {
        Theme::Town | Theme::Forest => vec![255; n],
        // Nearly dark, with faint glowing patches (fungus, seeping light).
        Theme::Cavern => (0..n)
            .map(|i| {
                let (x, y) = ((i as i32 % map.width) as f32, (i as i32 / map.width) as f32);
                let glow = (glow_noise(x / 7.0, y / 7.0, map.depth as u32) - 0.6).max(0.0) / 0.4;
                (15.0 + 45.0 * glow * glow) as u8
            })
            .collect(),
        // Each room its own level; corridors dim.
        Theme::Dungeon => {
            let rooms = heights::rooms(map);
            (0..n)
                .map(|i| match rooms[i] {
                    Some(room) => 50 + 25 * (hash(room as u32 ^ map.depth as u32) % 4) as u8,
                    None => 30,
                })
                .collect()
        }
    }
}

fn hash(v: u32) -> u32 {
    let h = v.wrapping_mul(0x27D4_EB2D);
    let h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h ^ (h >> 12)
}
 
fn glow_noise(x: f32, y: f32, seed: u32) -> f32 {
    let (x0, y0) = (x.floor(), y.floor());
    let (tx, ty) = (x - x0, y - y0);
    let (sx, sy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
    let at = |dx: i32, dy: i32| (hash((x0 as i32 + dx) as u32 ^ ((y0 as i32 + dy) as u32).wrapping_mul(0x9E37) ^ seed.wrapping_mul(0x51ED)) & 0xFFFF) as f32 / 65535.0;
    let top = at(0, 0) + (at(1, 0) - at(0, 0)) * sx;
    let bottom = at(0, 1) + (at(1, 1) - at(0, 1)) * sx;
    top + (bottom - top) * sy
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TileType;
 
    #[test]
    fn dungeon_rooms_are_lit_brighter_than_corridors() {
        let mut map = Map::new(5, 20, 9, "lit");
        for y in 2..7 {
            for x in 1..6 {
                let i = map.xy_idx(x, y);
                map.tiles[i] = TileType::Floor;
            }
        }
        for x in 6..15 {
            let i = map.xy_idx(x, 4);
            map.tiles[i] = TileType::Floor;
        }
        map.ambient = ambient_levels(&map, Theme::Dungeon);
        let (room, corridor) = (map.xy_idx(3, 4), map.xy_idx(10, 4));
        assert!(map.ambient[room] > map.ambient[corridor]);
        assert!(map.ambient_light(room).r > map.ambient_light(corridor).r);
    }
 
    #[test]
    fn outdoors_is_fully_lit_and_maps_without_levels_keep_the_old_ambient() {
        let map = Map::new(1, 4, 4, "field");
        assert_eq!(map.ambient_light(0).r, FALLBACK_AMBIENT.r);
        assert!(ambient_levels(&map, Theme::Town).iter().all(|&l| l == 255));
    }
}