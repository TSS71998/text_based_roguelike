use super::{heights, Theme};
use crate::render::textures::{self, TextureId};
use crate::{tile_def, Map, TileShape, TileType};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Surface {
    pub floor: TextureId,
    pub ceil: TextureId,
    pub wall: TextureId,
}

fn palette(theme: Theme) -> (&'static str, &'static str, &'static str, &'static str) {
    match theme {
        Theme::Town => ("planks_wall", "dirt", "dirt", "planks_floor"),
        Theme::Forest => ("hedge", "dirt", "dirt", "planks_floor"),
        Theme::Cavern => ("stone", "stone", "cave_floor", "ceiling_cave"),
        Theme::Dungeon => ("brick", "stone", "flagstone", "ceiling_stone"),
    }
}

const ROOM_STYLES: [(&str, &str); 4] = [("brick", "flagstone"), ("brick", "flagstone"), ("mossy_brick", "flagstone"), ("brick", "marble")];

pub fn build(map: &Map, theme: Theme) -> Vec<Surface> {
    let (wall, step, ground, ceil) = palette(theme);
    let rooms = if theme == Theme::Dungeon { heights::rooms(map) } else { vec![None; map.tiles.len()] };
    let seed = (map.depth as u32).wrapping_mul(0x2545_F491);
    let style = |room: usize| ROOM_STYLES[(hash(room as u32 ^ seed) % ROOM_STYLES.len() as u32) as usize];

    (0..map.tiles.len())
        .map(|i| {
            let tile = map.tiles[i];
            let opaque = tile_def(tile).opaque;
            let room = rooms[i].or_else(|| if opaque { neighbors4(map, i).find_map(|j| rooms[j]) } else { None });
            let (wall_tex, floor_tex) = room.map_or((wall, ground), style);
            let floor = match tile {
                _ if opaque && theme.has_sky() => wall_tex,
                TileType::Road => "cobble",
                TileType::Grass => "grass",
                TileType::ShallowWater | TileType::DeepWater => "water",
                TileType::WoodFloor | TileType::Bridge => "planks_floor",
                TileType::Gravel => "gravel",
                TileType::DownStairs => "stairs_down",
                TileType::UpStairs => "stairs_up",
                _ => floor_tex,
            };
            let wall = match tile_def(tile).shape {
                TileShape::Column => "stone",
                _ if opaque => wall_tex,
                _ => step,
            };
            Surface { floor: textures::id(floor), ceil: textures::id(ceil), wall: textures::id(wall) }
        })
        .collect()
}

fn neighbors4(map: &Map, idx: usize) -> impl Iterator<Item = usize> + '_ {
    let (x, y) = (idx as i32 % map.width, idx as i32 / map.width);
    [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
        .into_iter()
        .filter(move |&(nx, ny)| nx >= 0 && ny >= 0 && nx < map.width && ny < map.height)
        .map(|(nx, ny)| map.xy_idx(nx, ny))
}

fn hash(v: u32) -> u32 {
    let h = v.wrapping_mul(0x9E37_79B9);
    let h = (h ^ (h >> 15)).wrapping_mul(0x85EB_CA6B);
    h ^ (h >> 13)
}

#[cfg(test)]
mod tests {
    use super::*;
 
    #[test]
    fn tiles_get_their_themes_textures() {
        let mut map = Map::new(1, 6, 4, "town");
        for (x, tile) in [(1, TileType::Road), (2, TileType::WoodFloor), (3, TileType::Wall)] {
            let i = map.xy_idx(x, 1);
            map.tiles[i] = tile;
        }
        let s = build(&map, Theme::Town);
        let name = |id| textures::get().name(id).to_string();
        assert_eq!(name(s[map.xy_idx(1, 1)].floor), "cobble");
        assert_eq!(name(s[map.xy_idx(2, 1)].floor), "planks_floor");
        assert_eq!(name(s[map.xy_idx(3, 1)].wall), "planks_wall");
        assert_eq!(name(s[map.xy_idx(3, 1)].floor), "planks_wall", "a wall's top under the sky");
        assert_eq!(name(s[map.xy_idx(1, 1)].wall), "dirt", "risers of open tiles");
    }
 
    #[test]
    fn dungeon_rooms_each_have_one_style() {
        // A 6x6 room; its floor is one texture throughout, its walls another.
        let mut map = Map::new(4, 10, 10, "room");
        for y in 2..8 {
            for x in 2..8 {
                let i = map.xy_idx(x, y);
                map.tiles[i] = TileType::Floor;
            }
        }
        let s = build(&map, Theme::Dungeon);
        let floor = s[map.xy_idx(4, 4)].floor;
        assert!((2..8).all(|y| (2..8).all(|x| s[map.xy_idx(x, y)].floor == floor)));
        let wall = s[map.xy_idx(1, 4)].wall;
        assert_eq!(s[map.xy_idx(8, 4)].wall, wall);
        assert!(ROOM_STYLES.iter().any(|(w, f)| textures::id(w) == wall && textures::id(f) == floor));
    }
}