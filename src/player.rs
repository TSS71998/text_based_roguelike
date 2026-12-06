use crate::engine::{Ctx, Direction, Point};
use crate::map::heights;
use crate::{Facing, Faction, actions::Action, raws::Reaction, render::ViewMode};
use specs::prelude::*;

use super::{
    Attributes, BlocksTile, BlocksVisibility, Door, EntityMoved, HungerClock, HungerState, Item,
    Map, Player, Pools, Position, Renderable, RunState, State, TileType, Viewshed, WantsToMelee,
    WantsToPickupItem, gamelog::GameLog,
};
use std::cmp::{max, min};

pub fn try_move_player(delta_x: i32, delta_y: i32, ecs: &mut World) -> RunState {
    let mut positions = ecs.write_storage::<Position>();
    let players = ecs.read_storage::<Player>();
    let mut viewsheds = ecs.write_storage::<Viewshed>();
    let entities = ecs.entities();
    let combat_stats = ecs.read_storage::<Attributes>();
    let map = ecs.fetch::<Map>();
    let mut wants_to_melee = ecs.write_storage::<WantsToMelee>();
    let mut entity_moved = ecs.write_storage::<EntityMoved>();
    let mut doors = ecs.write_storage::<Door>();
    let mut blocks_visibility = ecs.write_storage::<BlocksVisibility>();
    let mut blocks_movement = ecs.write_storage::<BlocksTile>();
    let mut renderables = ecs.write_storage::<Renderable>();
    let factions = ecs.read_storage::<Faction>();
    let mut result = RunState::AwaitingInput;

    let mut swap_entities: Vec<(Entity, i32, i32)> = Vec::new();
    let mut height_note: Option<&str> = None;
    let mut fall: Option<(Entity, i32)> = None;

    for (entity, _player, pos, viewshed) in
        (&entities, &players, &mut positions, &mut viewsheds).join()
    {
        if pos.x + delta_x < 1
            || pos.x + delta_x > map.width - 1
            || pos.y + delta_y < 1
            || pos.y + delta_y > map.height - 1
        {
            return RunState::AwaitingInput;
        }
        let destination_idx = map.xy_idx(pos.x + delta_x, pos.y + delta_y);
        let from_idx = map.xy_idx(pos.x, pos.y);
        let step = map.step_between(from_idx, destination_idx);

        result = crate::spatial::for_each_tile_content_with_gamemode(
            destination_idx,
            |potential_target| {
                let mut hostile = true;
                if combat_stats.get(potential_target).is_some() {
                    if let Some(faction) = factions.get(potential_target) {
                        let reaction = crate::raws::faction_reaction(
                            &faction.name,
                            "Player",
                            &crate::raws::RAWS.lock().unwrap(),
                        );
                        if reaction != Reaction::Attack {
                            hostile = false;
                        }
                    }
                }
                if !hostile {
                    if step != heights::Step::Walk || map.step_between(destination_idx, from_idx) != heights::Step::Walk {
                        height_note = Some("You can't trade places across that ledge.");
                        return Some(RunState::AwaitingInput)
                    }
                    swap_entities.push((potential_target, pos.x, pos.y));

                    pos.x = min(map.width - 1, max(0, pos.x + delta_x));
                    pos.y = min(map.height - 1, max(0, pos.y + delta_y));
                    entity_moved
                        .insert(entity, EntityMoved {})
                        .expect("Unable to insert marker");

                    viewshed.dirty = true;
                    let mut ppos = ecs.write_resource::<Point>();
                    ppos.x = pos.x;
                    ppos.y = pos.y;
                    return Some(RunState::Ticking);
                } else {
                    let target = combat_stats.get(potential_target);
                    if let Some(_target) = target {
                        wants_to_melee
                            .insert(
                                entity,
                                WantsToMelee {
                                    target: potential_target,
                                },
                            )
                            .expect("Add target failed");
                        return Some(RunState::Ticking);
                    }
                }
                let door = doors.get_mut(potential_target);
                if let Some(door) = door {
                    door.open = true;
                    blocks_visibility.remove(potential_target);
                    blocks_movement.remove(potential_target);
                    let glyph = renderables.get_mut(potential_target).unwrap();
                    glyph.glyph = crate::engine::to_cp437('/');
                    viewshed.dirty = true;
                    return Some(RunState::Ticking);
                }
                None
            },
        );

        if !crate::spatial::is_blocked(destination_idx) && step == heights::Step::TooHigh {
            height_note = Some("That ledge is too high to climb.");
        } else if !crate::spatial::is_blocked(destination_idx) {
            if let heights::Step::Fall(damage) =step {
                fall = Some((entity, damage));
            }
            let old_idx = map.xy_idx(pos.x, pos.y);
            pos.x = min(map.width - 1, max(0, pos.x + delta_x));
            pos.y = min(map.height - 1, max(0, pos.y + delta_y));
            let new_idx = map.xy_idx(pos.x, pos.y);
            entity_moved
                .insert(entity, EntityMoved {})
                .expect("Unable to insert marker");
            crate::spatial::move_entity(entity, old_idx, new_idx);

            viewshed.dirty = true;
            let mut ppos = ecs.write_resource::<Point>();
            ppos.x = pos.x;
            ppos.y = pos.y;
            result = RunState::Ticking;
            match map.tiles[destination_idx] {
                TileType::DownStairs => result = RunState::NextLevel,
                TileType::UpStairs => result = RunState::PreviousLevel,
                _ => {}
            }
        }
    }

    for m in swap_entities.iter() {
        let their_pos = positions.get_mut(m.0);
        if let Some(their_pos) = their_pos {
            let old_idx = map.xy_idx(their_pos.x, their_pos.y);
            their_pos.x = m.1;
            their_pos.y = m.2;
            let new_idx = map.xy_idx(their_pos.x, their_pos.y);
            crate::spatial::move_entity(m.0, old_idx, new_idx);
            result = RunState::Ticking;
        }
    }

    if let Some(note) = height_note {
        ecs.fetch_mut::<GameLog>().entries.push(note.to_string());
    }
    if let Some((entity, damage)) = fall {
        crate::SufferDamage::new_damage(&mut ecs.write_storage::<crate::SufferDamage>(), entity, damage, false);
        ecs.fetch_mut::<GameLog>().entries.push(format!("You drop down and land hard, taking {damage} damage."));
    }

    result
}

fn get_item(ecs: &mut World) {
    let player_pos = ecs.fetch::<Point>();
    let player_entity = ecs.fetch::<Entity>();
    let entities = ecs.entities();
    let items = ecs.read_storage::<Item>();
    let positions = ecs.read_storage::<Position>();
    let mut gamelog = ecs.fetch_mut::<GameLog>();

    let mut target_item: Option<Entity> = None;
    for (item_entity, _item, position) in (&entities, &items, &positions).join() {
        if position.x == player_pos.x && position.y == player_pos.y {
            target_item = Some(item_entity);
        }
    }

    match target_item {
        None => gamelog
            .entries
            .push("There is nothing to pick up here.".to_string()),
        Some(item) => {
            let mut pickup = ecs.write_storage::<WantsToPickupItem>();
            pickup
                .insert(
                    *player_entity,
                    WantsToPickupItem {
                        collected_by: *player_entity,
                        item,
                    },
                )
                .expect("Unable to pickup item");
        }
    }
}

pub fn try_next_level(ecs: &mut World) -> bool {
    let player_pos = ecs.fetch::<Point>();
    let map = ecs.fetch::<Map>();
    let player_idx = map.xy_idx(player_pos.x, player_pos.y);
    if map.tiles[player_idx] == TileType::DownStairs {
        true
    } else {
        let mut gamelog = ecs.fetch_mut::<GameLog>();
        gamelog
            .entries
            .push("There is no way down from here".to_string());
        false
    }
}

pub fn try_previous_level(ecs: &mut World) -> bool {
    let player_pos = ecs.fetch::<Point>();
    let map = ecs.fetch::<Map>();
    let player_idx = map.xy_idx(player_pos.x, player_pos.y);
    if map.tiles[player_idx] == TileType::UpStairs {
        true
    } else {
        let mut gamelog = ecs.fetch_mut::<GameLog>();
        gamelog
            .entries
            .push("There is no way up from here".to_string());
        false
    }
}

fn skip_turn(ecs: &mut World) -> RunState {
    let player_entity = ecs.fetch::<Entity>();
    let viewshed_components = ecs.read_storage::<Viewshed>();
    let factions = ecs.read_storage::<Faction>();

    let worldmap_resource = ecs.fetch::<Map>();

    let mut can_heal = true;
    let viewshed = viewshed_components.get(*player_entity).unwrap();
    for tile in viewshed.visible_tiles.iter() {
        let idx = worldmap_resource.xy_idx(tile.x, tile.y);
        crate::spatial::for_each_tile_content(idx, |entity_id| {
            let faction = factions.get(entity_id);
            match faction {
                None => {}
                Some(faction) => {
                    let reaction = crate::raws::faction_reaction(
                        &faction.name,
                        "Player",
                        &crate::raws::RAWS.lock().unwrap(),
                    );
                    if reaction == Reaction::Attack {
                        can_heal = false;
                    }
                }
            }
        });
    }

    let hunger_clocks = ecs.read_storage::<HungerClock>();
    let hc = hunger_clocks.get(*player_entity);
    if let Some(hc) = hc {
        match hc.state {
            HungerState::Hungry => can_heal = false,
            HungerState::Starving => can_heal = false,
            _ => {}
        }
    }

    if can_heal {
        let mut health_components = ecs.write_storage::<Pools>();
        let pools = health_components.get_mut(*player_entity).unwrap();
        pools.hit_points.current = i32::min(pools.hit_points.current + 1, pools.hit_points.max);
    }
    RunState::Ticking
}

fn use_consumable_hotkey(gs: &mut State, key: i32) -> RunState {
    use super::{Consumable, InBackpack, WantsToUseItem};

    let consumables = gs.ecs.read_storage::<Consumable>();
    let backpack = gs.ecs.read_storage::<InBackpack>();
    let player_entity = gs.ecs.fetch::<Entity>();
    let entities = gs.ecs.entities();
    let mut carried_consumables = Vec::new();
    for (entity, carried_by, _consumable) in (&entities, &backpack, &consumables).join() {
        if carried_by.owner == *player_entity {
            carried_consumables.push(entity);
        }
    }

    if (key as usize) < carried_consumables.len() {
        use crate::components::Ranged;
        if let Some(ranged) = gs
            .ecs
            .read_storage::<Ranged>()
            .get(carried_consumables[key as usize])
        {
            return RunState::ShowTargeting {
                range: ranged.range,
                item: carried_consumables[key as usize],
            };
        }
        let mut intent = gs.ecs.write_storage::<WantsToUseItem>();
        intent
            .insert(
                *player_entity,
                WantsToUseItem {
                    item: carried_consumables[key as usize],
                    target: None,
                },
            )
            .expect("Unable to insert intent");
        return RunState::Ticking;
    }
    RunState::Ticking
}

pub fn player_input(gs: &mut State, ctx: &mut Ctx) -> RunState {
    let Some(key) = ctx.key else {
        return RunState::AwaitingInput;
    };
    let view = crate::render::effective_view(&gs.ecs);
    match crate::actions::action_for_key(key, view) {
        Some(action) => perform(gs, action),
        None => RunState::AwaitingInput,
    }
}

fn player_facing(ecs: &World) -> Direction {
    let player = *ecs.fetch::<Entity>();
    ecs.read_storage::<Facing>()
        .get(player)
        .map_or(Direction::North, |f| f.dir)
}

fn set_player_facing(ecs: &mut World, dir: Direction) {
    let player = *ecs.fetch::<Entity>();
    let _ = ecs.write_storage::<Facing>().insert(player, Facing { dir });
}

fn perform(gs: &mut State, action: Action) -> RunState {
    match action {
        Action::Move(dir) => {
            set_player_facing(&mut gs.ecs, dir);
            let (dx, dy) = dir.delta();
            try_move_player(dx, dy, &mut gs.ecs)
        }
        Action::Step(eighths) => {
            let (dx, dy) = player_facing(&gs.ecs).rotated(eighths).delta();
            try_move_player(dx, dy, &mut gs.ecs)
        }
        Action::Turn(eighths) => {
            let dir = player_facing(&gs.ecs).rotated(eighths);
            set_player_facing(&mut gs.ecs, dir);
            RunState::AwaitingInput
        }
        Action::ToggleView => {
            let mode = gs.ecs.fetch::<ViewMode>().toggled();
            *gs.ecs.write_resource::<ViewMode>() = mode;
            let facing = player_facing(&gs.ecs);
            if mode == ViewMode::FirstPerson && !facing.is_cardinal() {
                set_player_facing(&mut gs.ecs, facing.rotated(-1));
            }
            RunState::AwaitingInput
        }
        Action::ToggleMiniMap => {
            let mut minimap = gs.ecs.write_resource::<crate::render::Minimap>();
            minimap.visible = !minimap.visible;
            RunState::AwaitingInput
        }
        Action::UseHotkey(n) => use_consumable_hotkey(gs, n),
        Action::PickUp => {
            get_item(&mut gs.ecs);
            RunState::Ticking
        }
        Action::Inventory => RunState::ShowInventory,
        Action::Drop => RunState::ShowDropItem,
        Action::Remove => RunState::ShowRemoveItem,
        Action::SaveAndQuit => RunState::SaveGame,
        Action::CheatMenu => RunState::ShowCheatMenu,
        Action::Wait => skip_turn(&mut gs.ecs),
        Action::Descend => {
            if try_next_level(&mut gs.ecs) {
                RunState::NextLevel
            } else {
                RunState::Ticking
            }
        }
        Action::Ascend => {
            if try_previous_level(&mut gs.ecs) {
                RunState::PreviousLevel
            } else {
                RunState::Ticking
            }
        }
    }
}
