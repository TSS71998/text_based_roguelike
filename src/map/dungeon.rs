use super::{Map, TileType};
use crate::components::{Position, Viewshed};
use crate::engine::Point;
use crate::{OtherLevelPosition, map_builders};
use serde::{Deserialize, Serialize};
use specs::prelude::*;
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Default, Serialize, Deserialize)]
pub struct AreaId(pub u32);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Level {
    pub depth: i32,
    pub areas: Vec<AreaId>
}

#[derive(Default, Serialize, Deserialize, Clone)]
pub struct MasterDungeonMap {
    areas: HashMap<AreaId, Map>,
    levels: BTreeMap<i32, Level>,
    next_area: u32
}

impl MasterDungeonMap {
    pub fn new() -> MasterDungeonMap {
        MasterDungeonMap { areas: HashMap::new(), levels: BTreeMap::new(), next_area: 1 }
    }

    pub fn allocate_area(&mut self) -> AreaId {
        let id = AreaId(self.next_area.max(1));
        self.next_area = id.0 + 1;
        id
    }

    pub fn store_area(&mut self, map: &Map) -> AreaId {
        let id = if map.area == AreaId(0) { self.allocate_area() } else { map.area };
        let mut stored = map.clone();
        stored.area = id;
        self.next_area = self.next_area.max(id.0 + 1);
        let level = self.levels.entry(map.depth).or_insert_with(|| Level { depth: map.depth, areas: Vec::new() });
        if !level.areas.contains(&id) {
            level.areas.push(id);
        }
        self.areas.insert(id, stored);
        id
    }

    pub fn area(&self, id: AreaId) -> Option<&Map> {
        self.areas.get(&id)
    }

    pub fn level(&self, depth: i32) -> Option<&Level> {
        self.levels.get(&depth)
    }

    pub fn entry_area(&self, depth: i32) -> Option<AreaId> {
        self.levels.get(&depth).and_then(|l| l.areas.first().copied())
    }

    pub fn store_map(&mut self, map: &Map) {
        self.store_area(map);
    }

    pub fn has_map(&self, depth: i32) -> bool {
        self.entry_area(depth).is_some()
    }

    pub fn get_map(&self, depth: i32) -> Option<Map> {
        self.entry_area(depth).and_then(|id| self.areas.get(&id)).cloned()
    }

    pub fn areas_by_id(&self) -> Vec<&Map> {
        let mut maps: Vec<&Map> = self.areas.values().collect();
        maps.sort_by_key(|m| m.area);
        maps
    }

    pub fn from_maps(maps: impl IntoIterator<Item = Map>) -> MasterDungeonMap {
        let mut dungeon = MasterDungeonMap::new();
        let mut maps: Vec<Map> = maps.into_iter().collect();
        maps.sort_by_key(|m| m.area);
        for m in &maps {
            dungeon.store_area(m);
        }
        dungeon
    }
}

pub fn level_transition(ecs: &mut World, new_depth: i32, offset: i32) -> Option<Vec<Map>> {
    let dungeon_master = ecs.read_resource::<MasterDungeonMap>();

    if dungeon_master.has_map(new_depth) {
        std::mem::drop(dungeon_master);
        transition_to_existing_map(ecs, new_depth, offset);
        None
    } else {
        std::mem::drop(dungeon_master);
        Some(transition_to_new_map(ecs, new_depth))
    }
}

fn transition_to_new_map(ecs: &mut World, new_depth: i32) -> Vec<Map> {
    let mut rng = ecs.write_resource::<crate::engine::RandomNumberGenerator>();
    let mut builder = map_builders::level_builder(new_depth, &mut rng, 80, 50);
    builder.build_map(&mut rng);
    if new_depth > 1 {
        if let Some(pos) = &builder.build_data.starting_position {
            let up_idx = builder.build_data.map.xy_idx(pos.x, pos.y);
            builder.build_data.map.tiles[up_idx] = TileType::UpStairs;
        }
    }
    {
        let map = &mut builder.build_data.map;
        dress(map, super::Theme::for_depth(new_depth));
        map.area = ecs.write_resource::<MasterDungeonMap>().allocate_area();
    }
    let mapgen_history = builder.build_data.history.clone();
    let player_start;
    {
        let mut worldmap_resource = ecs.write_resource::<Map>();
        *worldmap_resource = builder.build_data.map.clone();
        player_start = builder
            .build_data
            .starting_position
            .as_mut()
            .unwrap()
            .clone();
    }

    std::mem::drop(rng);
    builder.spawn_entities(ecs);

    let (player_x, player_y) = (player_start.x, player_start.y);
    let mut player_position = ecs.write_resource::<Point>();
    *player_position = Point::new(player_x, player_y);
    let mut position_components = ecs.write_storage::<Position>();
    let player_entity = ecs.fetch::<Entity>();
    let player_pos_comp = position_components.get_mut(*player_entity);
    if let Some(player_pos_comp) = player_pos_comp {
        player_pos_comp.x = player_x;
        player_pos_comp.y = player_y;
    }

    let mut viewshed_components = ecs.write_storage::<Viewshed>();
    let vs = viewshed_components.get_mut(*player_entity);
    if let Some(vs) = vs {
        vs.dirty = true;
    }

    let mut dungeon_master = ecs.write_resource::<MasterDungeonMap>();
    dungeon_master.store_map(&builder.build_data.map);

    mapgen_history
}

fn transition_to_existing_map(ecs: &mut World, new_depth: i32, offset: i32) {
    let dungeon_master = ecs.read_resource::<MasterDungeonMap>();
    let map = dungeon_master.get_map(new_depth).unwrap();
    let mut world_resource = ecs.write_resource::<Map>();
    let player_entity = ecs.fetch::<Entity>();

    let w = map.width;
    let stair_type = if offset < 0 {
        TileType::DownStairs
    } else {
        TileType::UpStairs
    };
    for (idx, tt) in map.tiles.iter().enumerate() {
        if *tt == stair_type {
            let mut player_position = ecs.write_resource::<Point>();
            *player_position = Point::new(idx as i32 % w, idx as i32 / w);
            let mut position_components = ecs.write_storage::<Position>();
            let player_entity = ecs.fetch::<Entity>();
            let player_pos_comp = position_components.get_mut(*player_entity);
            if let Some(player_pos_comp) = player_pos_comp {
                player_pos_comp.x = idx as i32 % w;
                player_pos_comp.y = idx as i32 / w;
            }
        }
    }

    *world_resource = map;

    let mut viewshed_components = ecs.write_storage::<Viewshed>();
    let vs = viewshed_components.get_mut(*player_entity);
    if let Some(vs) = vs {
        vs.dirty = true;
    }
}

pub fn dress(map: &mut Map, theme: super::Theme) {
    map.cells = super::heights::build(map, theme);
    map.surfaces = super::surfaces::build(map, theme);
    map.ambient = super::atmosphere::ambient_levels(map, theme);
    map.atmosphere = super::Atmosphere::for_theme(theme);
    map.outdoors = theme.has_sky();
}

pub fn freeze_level_entities(ecs: &mut World) {
    let area = {
        let map = ecs.fetch::<Map>();
        let id = ecs.write_resource::<MasterDungeonMap>().store_area(&map);
        drop(map);
        ecs.write_resource::<Map>().area = id;
        id
    };
    let entities = ecs.entities();
    let mut positions = ecs.write_storage::<Position>();
    let mut other_level_positions = ecs.write_storage::<OtherLevelPosition>();
    let player_entity = ecs.fetch::<Entity>();

    let mut pos_to_delete: Vec<Entity> = Vec::new();
    for (entity, pos) in (&entities, &positions).join() {
        if entity != *player_entity {
            other_level_positions
                .insert(
                    entity,
                    OtherLevelPosition {
                        x: pos.x,
                        y: pos.y,
                        area
                    },
                )
                .expect("Insert falied");
            pos_to_delete.push(entity);
        }
    }

    for p in pos_to_delete.iter() {
        positions.remove(*p);
    }
}

pub fn thaw_level_entities(ecs: &World) {
    let entities = ecs.entities();
    let mut positions = ecs.write_storage::<Position>();
    let mut other_level_positions = ecs.write_storage::<OtherLevelPosition>();
    let player_entity = ecs.fetch::<Entity>();
    let area = ecs.fetch::<Map>().area;

    let mut pos_to_delete: Vec<Entity> = Vec::new();
    for (entity, pos) in (&entities, &other_level_positions).join() {
        if entity != *player_entity && pos.area == area {
            positions
                .insert(entity, Position { x: pos.x, y: pos.y })
                .expect("Insert falied");
            pos_to_delete.push(entity);
        }
    }

    for p in pos_to_delete.iter() {
        other_level_positions.remove(*p);
    }
}
