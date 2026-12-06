use super::Theme;
use crate::{tile_def, Map, TileShape, TileType};

pub const SKY: f32 = f32::INFINITY;
pub const STEP: f32 = 0.125;
pub const EYE: f32 = 0.5;
pub const MIN_HEADROOM: f32 = 0.875;
pub const MAX_CLIMB: f32 = 0.5;
pub const SAFE_DROP: f32 = 0.5;
const PIT_DEPTH: f32 = 6.0 * STEP;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Cell {
    pub floor: f32,
    pub ceil: f32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Walk,
    TooHigh,
    Fall(i32)
}

pub fn step(from: f32, to: f32) -> Step {
    if to - from > MAX_CLIMB + 1e-3 {
        Step::TooHigh
    } else if from - to > SAFE_DROP + 1e-3 {
        Step::Fall(1 + ((from - to - SAFE_DROP) / (2.0 * STEP) + 1e-3) as i32)
    } else {
        Step::Walk
    }
}

pub fn high_ground_bonus(attacker: f32, target: f32) -> i32 {
    let d = attacker - target;
    if d >= 2.0 * STEP - 1e-3 {
        1
    } else if d <= -2.0 * STEP + 1e-3 {
        -1
    } else {
        0
    }
}

pub fn build(map: &Map, theme: Theme) -> Vec<Cell> {
    let mut pit = vec![false; map.tiles.len()];
    let mut cells = shape(map, theme, &mut pit);
    make_climbable(map, &mut cells, &pit);
    cells
}

fn shape(map: &Map, theme: Theme, pit: &mut [bool]) -> Vec<Cell> {
    let seed = (map.depth as u32).wrapping_mul(0x9E37_79B9) ^ 0x51ED_270B;
    let (w, h) = (map.width, map.height);
    let opaque = |i: usize| tile_def(map.tiles[i]).opaque;
    let block = opaque;
    let water = |i: usize| matches!(map.tiles[i], TileType::ShallowWater | TileType::DeepWater);

    let near_water = |x: i32, y: i32| -> i32 {
        let mut best = 3;
        for dy in -2..=2 {
            for dx in -2..=2 {
                let (nx, ny) = (x + dx, y + dy);
                if nx >= 0 && ny >= 0 && nx < w && ny < h && water(map.xy_idx(nx, ny)) {
                    best = best.min(dx.abs().max(dy.abs()));
                }
            }
        }
        best
    };
    let water_scale = |x: i32, y: i32| match near_water(x, y) {
        0 | 1 => 0.0,
        2 => 0.5,
        _ => 1.0
    };
    let water_floor = |i: usize, level: f32| if map.tiles[i] == TileType::DeepWater { level - STEP } else { level };

    match theme {
        Theme::Town => (0..map.tiles.len())
            .map(|i| {
                let (x, y) = ((i as i32 % w), (i as i32 / w));
                match map.tiles[i] {
                    _ if block(i) => Cell { floor: 1.5, ceil: SKY },
                    TileType::WoodFloor => Cell { floor: STEP, ceil: 1.25 },
                    TileType::Grass => Cell { floor: quant(fbm(x as f32 / 9.0, y as f32 / 9.0, seed) * 0.375 * water_scale(x, y)), ceil: SKY },
                    TileType::ShallowWater | TileType::DeepWater => Cell { floor: water_floor(i, -0.25), ceil: SKY },
                    _ => Cell { floor: 0.0, ceil: SKY }
                }
            })
            .collect(),

        Theme::Forest => (0..map.tiles.len())
            .map(|i| {
                let (x, y) = ((i as i32 % w), (i as i32 / w));
                let ground = fbm(x as f32 / 7.0, y as f32 / 7.0, seed) * 0.75 * water_scale(x, y);
                match map.tiles[i] {
                    _ if block(i) => Cell { floor: quant(ground) + 1.75, ceil: SKY },
                    TileType::ShallowWater | TileType::DeepWater => Cell { floor: water_floor(i, -0.25), ceil: SKY },
                    TileType::Bridge => Cell { floor: STEP, ceil: SKY },
                    TileType::Road | TileType::Gravel => Cell { floor: quant(ground * 0.5), ceil: SKY },
                    _ => Cell { floor: quant(ground), ceil: SKY },
                }
            })
            .collect(),

        Theme::Cavern => (0..map.tiles.len())
            .map(|i| {
                let (x, y) = ((i as i32 % w), (i as i32 / w));
                let (fx, fy) = (x as f32, y as f32);
                let land = quant((fbm(fx / 6.0, fy / 6.0, seed) - 0.3) * 1.25 * water_scale(x, y));
                let headroom = quant(0.75 + fbm(fx / 5.0, fy / 5.0, seed ^ 0xC0FF_EE11) * 1.75);
                let floor = match map.tiles[i] {
                    TileType::ShallowWater | TileType::DeepWater => water_floor(i, -0.375),
                    TileType::Bridge => -STEP,
                    _ => land,
                };
                Cell { floor, ceil: land + headroom.max(MIN_HEADROOM) }
            })
            .collect(),

        Theme::Dungeon => dungeon(map, seed, pit),
    }
}

pub fn rooms(map: &Map) -> Vec<Option<usize>> {
    let (w, h) = (map.width, map.height);
    let n = map.tiles.len();
    let open = |x: i32, y: i32| x >= 0 && y >= 0 && x < w && y < h && !tile_def(map.tiles[map.xy_idx(x, y)]).opaque;
    let block_open = |x0: i32, y0: i32, r: i32| (y0 - r..=y0 + r).all(|y| (x0 - r..=x0 + r).all(|x| open(x, y)));

    let mut room = vec![false; n];
    for y in 0..h {
        for x in 0..w {
            if block_open(x, y, 1) {
                for (dx, dy) in (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy))) {
                    room[map.xy_idx(x + dx, y + dy)] = true;
                }
            }
        }
    }

    let mut label = vec![usize::MAX; n];
    let mut stack = Vec::new();
    for start in 0..n {
        if !room[start] || label[start] != usize::MAX {
            continue;
        }
        label[start] = start;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (x, y) = (i as i32 % w, i as i32 / w);
            for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
                if nx >= 0 && ny >= 0 && nx < w && ny < h {
                    let j = map.xy_idx(nx, ny);
                    if room[j] && label[j] == usize::MAX {
                        label[j] = start;
                        stack.push(j);
                    }
                }
            }
        }
    }
    (0..n).map(|i| room[i].then_some(label[i])).collect()
}

fn dungeon(map: &Map, seed: u32, pit: &mut [bool]) -> Vec<Cell> {
    let (w, h) = (map.width, map.height);
    let n = map.tiles.len();
    let open = |x: i32, y: i32| x >= 0 && y >= 0 && x < w && y < h && !tile_def(map.tiles[map.xy_idx(x, y)]).opaque;
    let block_open = |x0: i32, y0: i32, r: i32| (y0 - r..=y0 + r).all(|y| (x0 - r..=x0 + r).all(|x| open(x, y)));
    let labels = rooms(map);
    let middle: Vec<bool> = (0..n).map(|i| block_open(i as i32 % w, i as i32 / w, 2)).collect();
    let mut stack = Vec::new();

    const OFFSETS: [f32; 7] = [0.0, 0.0, STEP, 2.0 * STEP, 3.0 * STEP, -STEP, -2.0 * STEP];
    let mut cells: Vec<Cell> = (0..n)
        .map(|i| {
            let tile = map.tiles[i];
            if tile_def(tile).opaque {
                return Cell { floor: 0.0, ceil: 0.0 };
            }
            let (floor, ceil) = if let Some(room) = labels[i] {
                let r = hash(room as u32, 0, seed);
                let base = OFFSETS[(r % OFFSETS.len() as u32) as usize];
                let height = 1.5 + STEP * ((r >> 8) % 4) as f32;
                let feature = match (r >> 16) % 4 {
                    0 if middle[i] => 2.0 * STEP,  // dais
                    1 if middle[i] => {
                        pit[i] = true;
                        -PIT_DEPTH   
                    }
                    _ => 0.0,
                };
                (base + feature, base + height)
            } else {
                (0.0, 1.0)
            };
            let floor = match tile {
                TileType::ShallowWater | TileType::DeepWater => floor - 2.0 * STEP - if tile == TileType::DeepWater { STEP } else { 0.0 },
                _ if tile_def(tile).shape == TileShape::StairsDown => floor - 2.0 * STEP,
                _ => floor,
            };
            Cell { floor, ceil: ceil.max(floor + MIN_HEADROOM) }
        })
        .collect();

    let mut seen = vec![false; n];
    for start in 0..n {
        if !pit[start] || seen[start] {
            continue;
        }
        let mut blob = Vec::new();
        seen[start] = true;
        stack.push(start);
        while let Some(i) = stack.pop() {
            blob.push(i);
            for j in neighbors(map, i) {
                if pit[j] && !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
        blob.sort_unstable();
        let edge = blob.iter().copied().find(|&i| neighbors(map, i).any(|j| !pit[j] && tile_def(map.tiles[j]).walkable));
        if let Some(ramp) = edge {
            pit[ramp] = false;
            cells[ramp].floor += PIT_DEPTH / 2.0;
        }
    }
    cells
}

fn neighbors(map: &Map, idx: usize) -> impl Iterator<Item = usize> + '_ {
    let (x, y) = (idx as i32 % map.width, idx as i32 / map.width);
    (-1..=1)
        .flat_map(move |dy| (-1..=1).map(move |dx| (x + dx, y + dy)))
        .filter(move |&(nx, ny)| (nx, ny) != (x, y) && nx >= 0 && ny >= 0 && nx < map.width && ny < map.height)
        .map(|(nx, ny)| map.xy_idx(nx, ny))
}

fn make_climbable(map: &Map, cells: &mut [Cell], pit: &[bool]) {
    let walkable = |i: usize| tile_def(map.tiles[i]).walkable && !tile_def(map.tiles[i]).opaque;
    loop {
        let mut changed = false;
        for i in 0..cells.len() {
            if !walkable(i) {
                continue;
            }
            for j in neighbors(map, i) {
                if walkable(j) && cells[j].floor - cells[i].floor > MAX_CLIMB + 1e-3 && !(pit[i] && !pit[j]) {
                    cells[i].floor = cells[j].floor - MAX_CLIMB;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    for c in cells.iter_mut() {
        if c.ceil.is_finite() {
            c.ceil = c.ceil.max(c.floor + MIN_HEADROOM);
        }
    }
}

pub fn closed_door(map: &Map, cells: &[Cell], idx: usize) -> Cell {
    let (x, y) = (idx as i32 % map.width, idx as i32 / map.width);
    let wall = [(x- 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
        .into_iter()
        .filter(|&(nx, ny)| nx >= 0 && ny >= 0 && nx < map.width && ny < map.height)
        .map(|(nx, ny)| map.xy_idx(nx, ny))
        .filter(|&i| tile_def(map.tiles[i]).opaque)
        .map(|i| cells[i].floor)
        .fold(f32::NEG_INFINITY, f32::max);
    Cell { floor: if wall.is_finite() { wall } else { 1.5 }, ceil: SKY }
}

fn quant(v: f32) -> f32 {
    (v / STEP).round() * STEP
}

fn hash(x: u32, y: u32, seed: u32) -> u32 {
    let mut h = x.wrapping_mul(0x8DA6_B343) ^ y.wrapping_mul(0xD816_3841) ^ seed;
    h = (h ^ (h >> 13)).wrapping_mul(0x5BD1_E995);
    h ^ (h >> 15)
}

/// Smooth value noise in 0..1.
fn noise(x: f32, y: f32, seed: u32) -> f32 {
    let (x0, y0) = (x.floor(), y.floor());
    let (tx, ty) = (x - x0, y - y0);
    let (sx, sy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
    let at = |dx: i32, dy: i32| (hash((x0 as i32 + dx) as u32, (y0 as i32 + dy) as u32, seed) & 0xFFFF) as f32 / 65535.0;
    let top = at(0, 0) + (at(1, 0) - at(0, 0)) * sx;
    let bottom = at(0, 1) + (at(1, 1) - at(0, 1)) * sx;
    top + (bottom - top) * sy
}

/// Two octaves of noise, 0..1.
fn fbm(x: f32, y: f32, seed: u32) -> f32 {
    (noise(x, y, seed) * 2.0 + noise(x * 2.3 + 17.0, y * 2.3 + 5.0, seed ^ 0xABCD)) / 3.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dungeon_map() -> Map {
        // Two 5x5 rooms joined by a corridor along y = 5.
        let mut map = Map::new(5, 20, 11, "heights");
        let mut carve = |x: i32, y: i32| {
            let i = map.xy_idx(x, y);
            map.tiles[i] = TileType::Floor;
        };
        for y in 3..8 {
            for x in 1..6 {
                carve(x, y);
            }
            for x in 13..18 {
                carve(x, y);
            }
        }
        for x in 6..13 {
            carve(x, 5);
        }
        map
    }

    fn cave_map(theme_depth: i32) -> Map {
        let mut map = Map::new(theme_depth, 40, 30, "open");
        for y in 1..29 {
            for x in 1..39 {
                let i = map.xy_idx(x, y);
                map.tiles[i] = if (x - 20).abs() + (y - 15).abs() < 3 { TileType::ShallowWater } else { TileType::Floor };
            }
        }
        map
    }

    #[test]
    fn steps_climb_fall_and_high_ground() {
        assert_eq!(step(0.0, MAX_CLIMB), Step::Walk);
        assert_eq!(step(0.0, MAX_CLIMB + STEP), Step::TooHigh);
        assert_eq!(step(SAFE_DROP, 0.0), Step::Walk, "a safe drop is just a step");
        assert_eq!(step(0.75, 0.0), Step::Fall(2));
        assert_eq!(step(1.5, 0.0), Step::Fall(5));
        assert_eq!(high_ground_bonus(0.25, 0.0), 1);
        assert_eq!(high_ground_bonus(0.0, 0.25), -1);
        assert_eq!(high_ground_bonus(0.125, 0.0), 0);
    }
 
    #[test]
    fn cliffs_are_smoothed_into_steps_but_pits_keep_their_drop() {
        // A corridor of floor along y = 1: x = 1..8.
        let mut map = Map::new(4, 10, 3, "cliff");
        for x in 1..9 {
            let i = map.xy_idx(x, 1);
            map.tiles[i] = TileType::Floor;
        }
        let mut cells = vec![Cell { floor: 0.0, ceil: 3.0 }; 30];
        // A cliff 1.5 high at x = 5, and a pit at x = 2.
        for x in 5..9 {
            cells[map.xy_idx(x, 1)].floor = 1.5;
        }
        cells[map.xy_idx(2, 1)].floor = -0.75;
        let mut pit = vec![false; 30];
        pit[map.xy_idx(2, 1)] = true;
        make_climbable(&map, &mut cells, &pit);
        for x in 1..8 {
            let (a, b) = (cells[map.xy_idx(x, 1)].floor, cells[map.xy_idx(x + 1, 1)].floor);
            if x != 1 && x != 2 {
                assert!((b - a).abs() <= MAX_CLIMB + 1e-3, "x {x}: {a} -> {b}");
            }
        }
        assert_eq!(cells[map.xy_idx(5, 1)].floor, 1.5, "the high ground stays high");
        assert_eq!(cells[map.xy_idx(2, 1)].floor, -0.75, "the pit stays a pit");
    }

    #[test]
    fn dungeon_rooms_are_tall_and_corridors_low() {
        let map = dungeon_map();
        let cells = build(&map, Theme::Dungeon);
        let at = |x, y| cells[map.xy_idx(x, y)];
        let corridor = at(9, 5);
        assert_eq!((corridor.floor, corridor.ceil), (0.0, 1.0));
        for room in [at(3, 5), at(15, 5)] {
            assert!(room.ceil - room.floor >= 1.5, "{room:?}");
        }
        // Each room is one level (its middle may hold a dais or pit).
        let edge = at(1, 3).floor;
        assert!((1..6).all(|x| at(x, 3).floor == edge));
    }

    #[test]
    fn heights_are_deterministic_snapped_and_leave_headroom() {
        for (theme, map) in [(Theme::Dungeon, dungeon_map()), (Theme::Cavern, cave_map(3)), (Theme::Forest, cave_map(2)), (Theme::Town, cave_map(1))] {
            let cells = build(&map, theme);
            assert_eq!(cells, build(&map, theme));
            for (i, c) in cells.iter().enumerate() {
                assert_eq!(c.floor, quant(c.floor), "{theme:?}: floors snap to steps");
                if !tile_def(map.tiles[i]).opaque {
                    assert!(c.ceil - c.floor >= MIN_HEADROOM, "{theme:?} {i}: {c:?}");
                }
            }
        }
    }

    #[test]
    fn caves_vary_and_pools_sit_below_the_shore() {
        let map = cave_map(3);
        let cells = build(&map, Theme::Cavern);
        let floors: Vec<f32> = cells.iter().zip(&map.tiles).filter(|(_, t)| **t == TileType::Floor).map(|(c, _)| c.floor).collect();
        let distinct = floors.iter().map(|f| (f / STEP) as i32).collect::<std::collections::BTreeSet<_>>();
        assert!(distinct.len() >= 3, "cave floors should vary: {distinct:?}");
        let pool = cells[map.xy_idx(20, 15)];
        let shore = cells[map.xy_idx(20, 12)];
        assert!(pool.floor < shore.floor);
        // Neighbouring ground never jumps more than a low step.
        for y in 1..28 {
            for x in 1..38 {
                let (a, b) = (cells[map.xy_idx(x, y)], cells[map.xy_idx(x + 1, y)]);
                if map.tiles[map.xy_idx(x, y)] == TileType::Floor && map.tiles[map.xy_idx(x + 1, y)] == TileType::Floor {
                    assert!((a.floor - b.floor).abs() <= 3.0 * STEP, "({x},{y}) {a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn outdoor_walls_are_blocks_under_the_sky() {
        let mut map = cave_map(2);
        let i = map.xy_idx(5, 5);
        map.tiles[i] = TileType::Wall;
        let cells = build(&map, Theme::Forest);
        assert!(cells[i].floor > 1.0 + EYE && cells[i].ceil == SKY);
        let roofed = build(&map, Theme::Town);
        assert_eq!(roofed[i].ceil, SKY);
        // Doors are stored as floor: whether one is closed changes during play, so the
        // renderer raises closed ones (see `closed_door`).
        let door = map.xy_idx(8, 8);
        map.view_blocked[door] = true;
        let cells = build(&map, Theme::Town);
        assert_eq!(cells[door].floor, 0.0);
        let beside = map.xy_idx(9, 8);
        map.tiles[beside] = TileType::Wall;
        let cells = build(&map, Theme::Town);
        assert_eq!(closed_door(&map, &cells, door).floor, 1.5, "as tall as the wall beside it");
    }
}