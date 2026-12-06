use super::{Map, Position, Rect, SHOW_MAPGEN_VISUALIZER, TileType, spawner};
mod simple_map;
use crate::engine::RandomNumberGenerator;
use simple_map::SimpleMapBuilder;
mod bsp_dungeon;
use bsp_dungeon::BspDungeonBuilder;
mod bsp_interior;
use bsp_interior::BspInteriorBuilder;
mod cellular_automata;
use cellular_automata::CellularAutomataBuilder;
mod drunkard;
use drunkard::*;
mod maze;
use maze::*;
mod dla;
use dla::*;
mod voronoi;
use voronoi::*;
mod waveform_collapse;
use waveform_collapse::*;
mod prefab_builder;
use prefab_builder::*;
mod room_based_spawner;
use room_based_spawner::*;
mod room_based_starting_position;
use room_based_starting_position::*;
mod rooms_based_stairs;
use rooms_based_stairs::*;
mod area_starting_points;
use area_starting_points::*;
mod cull_unreachable;
use cull_unreachable::*;
mod voronoi_spawning;
use voronoi_spawning::*;
mod distant_exits;
use distant_exits::*;
mod room_exploder;
use room_exploder::*;
mod room_corner_rounding;
use room_corner_rounding::*;
mod rooms_corridors_dogleg;
use rooms_corridors_dogleg::*;
mod rooms_corridors_bsp;
use rooms_corridors_bsp::*;
mod rooms_corridors_nearest;
use rooms_corridors_nearest::*;
mod rooms_corridors_lines;
use rooms_corridors_lines::*;
mod room_corridor_spawner;
use room_corridor_spawner::*;
mod door_placement;
use door_placement::*;
mod room_sorter;
use room_sorter::*;
mod room_draw;
use room_draw::*;
mod town;
use town::town_builder;
mod forest;
use forest::forest_builder;
mod limestone_cavern;
use limestone_cavern::*;
mod common;
use common::*;
use specs::prelude::*;

pub struct BuilderMap {
    pub spawn_list: Vec<(usize, String)>,
    pub map: Map,
    pub starting_position: Option<Position>,
    pub rooms: Option<Vec<Rect>>,
    pub corridors: Option<Vec<Vec<usize>>>,
    pub history: Vec<Map>,
    pub width: i32,
    pub height: i32,
}

impl BuilderMap {
    fn take_snapshot(&mut self) {
        if SHOW_MAPGEN_VISUALIZER {
            let mut snapshot = self.map.clone();
            for v in snapshot.revealed_tiles.iter_mut() {
                *v = true;
            }
            self.history.push(snapshot);
        }
    }
}

pub struct BuilderChain {
    starter: Option<Box<dyn InitialMapBuilder>>,
    builders: Vec<Box<dyn MetaMapBuilder>>,
    pub build_data: BuilderMap,
}

impl BuilderChain {
    pub fn new<S: ToString>(new_depth: i32, width: i32, height: i32, name: S) -> BuilderChain {
        BuilderChain {
            starter: None,
            builders: Vec::new(),
            build_data: BuilderMap {
                spawn_list: Vec::new(),
                map: Map::new(new_depth, width, height, name),
                starting_position: None,
                rooms: None,
                corridors: None,
                history: Vec::new(),
                width,
                height,
            },
        }
    }

    pub fn start_with(&mut self, starter: Box<dyn InitialMapBuilder>) {
        match self.starter {
            None => self.starter = Some(starter),
            Some(_) => panic!("You can only have one starting builder."),
        };
    }

    pub fn with(&mut self, metabuilder: Box<dyn MetaMapBuilder>) {
        self.builders.push(metabuilder);
    }

    pub fn build_map(&mut self, rng: &mut crate::engine::RandomNumberGenerator) {
        match &mut self.starter {
            None => panic!("Cannot run a map builder chain without a starting build system."),
            Some(starter) => {
                starter.build_map(rng, &mut self.build_data);
            }
        }

        for metabuilder in self.builders.iter_mut() {
            metabuilder.build_map(rng, &mut self.build_data);
        }
    }

    pub fn spawn_entities(&mut self, ecs: &mut World) {
        for entity in self.build_data.spawn_list.iter() {
            spawner::spawn_entity(ecs, &(&entity.0, &entity.1));
        }
    }
}

pub trait InitialMapBuilder {
    fn build_map(
        &mut self,
        rng: &mut crate::engine::RandomNumberGenerator,
        build_data: &mut BuilderMap,
    );
}

pub trait MetaMapBuilder {
    fn build_map(
        &mut self,
        rng: &mut crate::engine::RandomNumberGenerator,
        build_data: &mut BuilderMap,
    );
}

pub fn level_builder(
    new_depth: i32,
    rng: &mut crate::engine::RandomNumberGenerator,
    width: i32,
    height: i32,
) -> BuilderChain {
    crate::engine::log(format!("Depth: {}", new_depth));
    match new_depth {
        1 => town_builder(new_depth, rng, width, height),
        2 => forest_builder(new_depth, rng, width, height),
        3 => limestone_cavern_builder(new_depth, rng, width, height),
        _ => random_builder(new_depth, rng, width, height),
    }
}

pub fn random_builder(
    new_depth: i32,
    rng: &mut crate::engine::RandomNumberGenerator,
    width: i32,
    height: i32,
) -> BuilderChain {
    let mut builder = BuilderChain::new(new_depth, width, height, "New Map");
    let type_roll = rng.roll_dice(1, 2);
    match type_roll {
        1 => random_room_builder(rng, &mut builder),
        _ => random_shape_builder(rng, &mut builder),
    }

    if rng.roll_dice(1, 3) == 1 {
        builder.with(WaveformCollapseBuilder::new());

        let (start_x, start_y) = random_starting_position(rng);
        builder.with(AreaStartingPosition::new(start_x, start_y));

        builder.with(VoronoiSpawning::new());
        builder.with(DistantExit::new());
    }

    if rng.roll_dice(1, 20) == 1 {
        builder.with(PrefabBuilder::sectional(
            prefab_builder::prefab_sections::UNDERGROUND_FORT,
        ));
    }

    builder.with(DoorPlacement::new());
    builder.with(PrefabBuilder::vaults());

    builder
}

fn random_shape_builder(
    rng: &mut crate::engine::RandomNumberGenerator,
    builder: &mut BuilderChain,
) {
    let builder_roll = rng.roll_dice(1, 16);
    match builder_roll {
        1 => builder.start_with(CellularAutomataBuilder::new()),
        2 => builder.start_with(DrunkardsWalkBuilder::open_area()),
        3 => builder.start_with(DrunkardsWalkBuilder::open_halls()),
        4 => builder.start_with(DrunkardsWalkBuilder::winding_passages()),
        5 => builder.start_with(DrunkardsWalkBuilder::fat_passages()),
        6 => builder.start_with(DrunkardsWalkBuilder::fearful_symmetry()),
        7 => builder.start_with(MazeBuilder::new()),
        8 => builder.start_with(DLABuilder::walk_inwards()),
        9 => builder.start_with(DLABuilder::walk_outwards()),
        10 => builder.start_with(DLABuilder::central_attractor()),
        11 => builder.start_with(DLABuilder::insectoid()),
        12 => builder.start_with(VoronoiCellBuilder::pythagoras()),
        13 => builder.start_with(VoronoiCellBuilder::manhattan()),
        _ => builder.start_with(PrefabBuilder::constant(
            prefab_builder::prefab_level::WFC_POPULATED,
        )),
    }

    builder.with(AreaStartingPosition::new(XStart::CENTER, YStart::CENTER));
    builder.with(CullUnreachable::new());

    let (start_x, start_y) = random_starting_position(rng);
    builder.with(AreaStartingPosition::new(start_x, start_y));

    builder.with(VoronoiSpawning::new());
    builder.with(DistantExit::new());
}

fn random_room_builder(rng: &mut RandomNumberGenerator, builder: &mut BuilderChain) {
    let build_roll = rng.roll_dice(1, 3);
    match build_roll {
        1 => builder.start_with(SimpleMapBuilder::new()),
        2 => builder.start_with(BspDungeonBuilder::new()),
        _ => builder.start_with(BspInteriorBuilder::new()),
    }

    if build_roll != 3 {
        let sort_roll = rng.roll_dice(1, 5);
        match sort_roll {
            1 => builder.with(RoomSorter::new(RoomSort::LEFTMOST)),
            2 => builder.with(RoomSorter::new(RoomSort::RIGHTMOST)),
            3 => builder.with(RoomSorter::new(RoomSort::TOPMOST)),
            4 => builder.with(RoomSorter::new(RoomSort::BOTTOMMOST)),
            _ => builder.with(RoomSorter::new(RoomSort::CENTRAL)),
        }

        builder.with(RoomDrawer::new());

        let corridor_roll = rng.roll_dice(1, 4);
        match corridor_roll {
            1 => builder.with(DoglegCorridors::new()),
            2 => builder.with(NearestCorridors::new()),
            3 => builder.with(StraightLineCorridors::new()),
            _ => builder.with(BspCorridors::new()),
        }

        let cspawn_roll = rng.roll_dice(1, 2);
        if cspawn_roll == 1 {
            builder.with(CorridorSpawner::new());
        }

        let modifer_roll = rng.roll_dice(1, 6);
        match modifer_roll {
            1 => builder.with(RoomExploder::new()),
            _ => builder.with(RoomCornerRounder::new()),
        }
    }

    let start_roll = rng.roll_dice(1, 2);
    match start_roll {
        1 => builder.with(RoomBasedStartingPosition::new()),
        _ => {
            let (start_x, start_y) = random_starting_position(rng);
            builder.with(AreaStartingPosition::new(start_x, start_y));
        }
    }

    let exit_roll = rng.roll_dice(1, 2);
    match exit_roll {
        1 => builder.with(RoomBasedStairs::new()),
        _ => builder.with(DistantExit::new()),
    }

    let spawn_roll = rng.roll_dice(1, 2);
    match spawn_roll {
        1 => builder.with(RoomBasedSpawner::new()),
        _ => builder.with(VoronoiSpawning::new()),
    }
}

fn random_starting_position(rng: &mut RandomNumberGenerator) -> (XStart, YStart) {
    let x;
    let xroll = rng.roll_dice(1, 3);
    match xroll {
        1 => x = XStart::LEFT,
        2 => x = XStart::CENTER,
        _ => x = XStart::RIGHT,
    }

    let y;
    let yroll = rng.roll_dice(1, 3);
    match yroll {
        1 => y = YStart::BOTTOM,
        2 => y = YStart::CENTER,
        _ => y = YStart::TOP,
    }

    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reach(map: &Map, start: usize, ok: impl Fn(usize, usize) -> bool) -> Vec<bool> {
        let mut seen = vec![false; map.tiles.len()];
        let mut stack = vec![start];
        seen[start] = true;
        while let Some(i) = stack.pop() {
            let (x, y) = (i as i32 % map.width, i as i32 / map.width);
            for (dx, dy) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= map.width || ny >= map.height {
                    continue;
                }
                let j = map.xy_idx(nx, ny);
                if !seen[j] && crate::tile_walkable(map.tiles[j]) && ok(i, j) {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
        seen
    }
 
    #[test]
    fn heights_never_cut_off_part_of_a_level() {
        use crate::map::heights::{self, Step};
        crate::raws::load_raws();
        let (mut pits, mut checked) = (0, 0);
        for seed in 0..40 {
            let mut rng = crate::engine::RandomNumberGenerator::seeded(seed);
            let depth = 1 + (seed as i32 % 9);
            let mut builder = level_builder(depth, &mut rng, 80, 50);
            builder.build_map(&mut rng);
            let mut map = builder.build_data.map.clone();
            map.cells = heights::build(&map, crate::Theme::for_depth(depth));
            let Some(start) = builder.build_data.starting_position.as_ref().map(|p| map.xy_idx(p.x, p.y)) else { continue };
            checked += 1;
            // The player climbs ordinary steps and may jump down; to come back they need a way up.
            let player = |a: usize, b: usize| map.step_between(a, b) != Step::TooHigh;
            let flat = reach(&map, start, |_, _| true);
            let there = reach(&map, start, player);
            let back = reach(&map, start, |a, b| player(b, a));
            for i in 0..map.tiles.len() {
                if flat[i] {
                    assert!(there[i] && back[i], "seed {seed} depth {depth}: tile {i} cut off (reach {} / return {})", there[i], back[i]);
                }
            }
            // Count the one-way drops (into pits), to be sure the feature appears.
            let w = map.width as usize;
            pits += (w..map.tiles.len() - w)
                .filter(|&i| crate::tile_walkable(map.tiles[i]))
                .filter(|&i| [i - 1, i + 1, i - w, i + w].into_iter().any(|j| crate::tile_walkable(map.tiles[j]) && matches!(map.step_between(i, j), Step::Fall(_))))
                .count();
        }
        assert!(checked >= 30, "only {checked} levels had a start to check from");
        assert!(pits > 0, "no level had a pit to jump into");
    }
 
    #[test]
    fn every_builder_keeps_the_level_depth() {
        // The waveform-collapse builder used to reset it to 0, so those levels were filed
        // under the wrong depth and spawned depth-0 monsters.
        crate::raws::load_raws();
        for seed in 0..40 {
            let mut rng = crate::engine::RandomNumberGenerator::seeded(seed);
            let depth = 4 + (seed as i32 % 6);
            let mut builder = level_builder(depth, &mut rng, 80, 50);
            builder.build_map(&mut rng);
            assert_eq!(builder.build_data.map.depth, depth, "seed {seed}");
        }
    }
}