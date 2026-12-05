use crate::engine::{Ctx, GameState, Point};
use specs::prelude::*;
use specs::saveload::SimpleMarkerAllocator;
use std::sync::atomic::{AtomicU64, Ordering};

pub mod engine;
mod map;
pub use map::*;
mod components;
pub use components::*;
mod player;
pub use player::*;
mod rect;
pub use rect::*;
mod visibility_system;
use visibility_system::VisibilitySystem;
mod map_indexing_system;
use map_indexing_system::MapIndexingSystem;
mod melee_combat_system;
use melee_combat_system::MeleeCombatSystem;
mod damage_system;
use damage_system::DamageSystem;
mod gamelog;
mod gui;
mod inventory_system;
mod spawner;
use inventory_system::*;
mod gamesystem;
pub use gamesystem::*;

mod actions;
pub mod ai;
pub mod hunger_system;
pub mod lighting_system;
pub mod map_builders;
pub mod particle_system;
pub mod presentation;
pub mod random_table;
pub mod raws;
pub mod render;
pub mod rex_assets;
pub mod saveload_system;
pub mod spatial;
pub mod trigger_system;

const SHOW_MAPGEN_VISUALIZER: bool = false;
static GAME_TICK: AtomicU64 = AtomicU64::new(0);

#[derive(PartialEq, Copy, Clone)]
pub enum RunState {
    AwaitingInput,
    PreRun,
    Ticking,
    ShowInventory,
    ShowDropItem,
    ShowTargeting {
        range: i32,
        item: Entity,
    },
    MainMenu {
        menu_selection: gui::MainMenuSelection,
    },
    SaveGame,
    NextLevel,
    PreviousLevel,
    ShowRemoveItem,
    GameOver,
    MagicMapReveal {
        row: i32,
    },
    MapGeneration,
    ShowCheatMenu,
}
pub struct State {
    pub ecs: World,
    mapgen_next_state: Option<RunState>,
    mapgen_history: Vec<Map>,
    mapgen_index: usize,
    mapgen_timer: f32,
}

impl State {
    fn run_systems(&mut self) {
        let mut vis = VisibilitySystem {};
        vis.run_now(&self.ecs);
        let mut triggers = trigger_system::TriggerSystem {};
        triggers.run_now(&self.ecs);
        let mut mapindex = MapIndexingSystem {};
        mapindex.run_now(&self.ecs);
        let mut melee = MeleeCombatSystem {};
        melee.run_now(&self.ecs);
        let mut damage = DamageSystem {};
        damage.run_now(&self.ecs);
        let mut pickup = ItemCollectionSystem {};
        pickup.run_now(&self.ecs);
        let mut potions = ItemUseSystem {};
        potions.run_now(&self.ecs);
        let mut drop_items = ItemDropSystem {};
        drop_items.run_now(&self.ecs);
        let mut remove_items = ItemRemoveSystem {};
        remove_items.run_now(&self.ecs);
        let mut hunger = hunger_system::HungerSystem {};
        hunger.run_now(&self.ecs);
        let mut particles = particle_system::ParticleSpawnSystem {};
        particles.run_now(&self.ecs);
        let mut lighting = lighting_system::LightingSystem {};
        lighting.run_now(&self.ecs);
        let mut initiative = ai::InitiativeSystem {};
        initiative.run_now(&self.ecs);
        let mut turnstatus = ai::TurnStatusSystem {};
        turnstatus.run_now(&self.ecs);
        let mut quipper = ai::QuipSystem {};
        quipper.run_now(&self.ecs);
        let mut adjacent = ai::AdjacentAI {};
        adjacent.run_now(&self.ecs);
        let mut visible = ai::VisibleAI {};
        visible.run_now(&self.ecs);
        let mut approach = ai::ApproachAI {};
        approach.run_now(&self.ecs);
        let mut flee = ai::FleeAI {};
        flee.run_now(&self.ecs);
        let mut defaultmove = ai::DefaultMoveAI {};
        defaultmove.run_now(&self.ecs);
        let mut chasing = ai::ChaseAI {};
        chasing.run_now(&self.ecs);

        self.ecs.maintain();
    }
}

impl GameState for State {
    fn tick(&mut self, ctx: &mut Ctx) {
        let mut newrunstate;
        {
            let runstate = self.ecs.fetch::<RunState>();
            newrunstate = *runstate;
        }

        render::clear_layers(ctx);
        particle_system::cull_dead_particles(&mut self.ecs, ctx);
        let started_state = newrunstate;

        match newrunstate {
            RunState::MainMenu { .. } => {}
            RunState::GameOver { .. } => {}
            _ => gui::draw_ui(&self.ecs, ctx),
        }

        match newrunstate {
            RunState::MapGeneration => {
                if !SHOW_MAPGEN_VISUALIZER {
                    newrunstate = self.mapgen_next_state.unwrap();
                }
                render::clear_layers(ctx);
                if self.mapgen_index < self.mapgen_history.len() {
                    render::top_down::render_debug_map(
                        &self.mapgen_history[self.mapgen_index],
                        ctx,
                    );
                }

                self.mapgen_timer += ctx.frame_time_ms;
                if self.mapgen_timer > 300.0 {
                    self.mapgen_timer = 0.0;
                    self.mapgen_index += 1;
                    if self.mapgen_index >= self.mapgen_history.len() {
                        newrunstate = self.mapgen_next_state.unwrap();
                    }
                }
            }
            RunState::PreRun => {
                self.run_systems();
                self.ecs.maintain();
                newrunstate = RunState::AwaitingInput;
            }
            RunState::AwaitingInput => {
                let ready = self.ecs.fetch::<presentation::Presentation>().input_ready();
                ctx.key = self
                    .ecs
                    .write_resource::<presentation::Presentation>()
                    .filter_key(ctx.key, ready);
                newrunstate = player_input(self, ctx);
            }
            RunState::Ticking => {
                while newrunstate == RunState::Ticking {
                    self.run_systems();
                    self.ecs.maintain();
                    GAME_TICK.fetch_add(1, Ordering::Relaxed);
                    match *self.ecs.fetch::<RunState>() {
                        RunState::AwaitingInput => newrunstate = RunState::AwaitingInput,
                        RunState::MagicMapReveal { .. } => {
                            newrunstate = RunState::MagicMapReveal { row: 0 }
                        }
                        _ => newrunstate = RunState::Ticking,
                    }
                }
            }
            RunState::ShowInventory => {
                let result = gui::show_inventory(self, ctx);
                match result.0 {
                    gui::ItemMenuResult::Cancel => newrunstate = RunState::AwaitingInput,
                    gui::ItemMenuResult::NoResponse => {}
                    gui::ItemMenuResult::Selected => {
                        let item_entity = result.1.unwrap();
                        let is_ranged = self.ecs.read_storage::<Ranged>();
                        let is_item_ranged = is_ranged.get(item_entity);
                        if let Some(is_item_ranged) = is_item_ranged {
                            newrunstate = RunState::ShowTargeting {
                                range: is_item_ranged.range,
                                item: item_entity,
                            }
                        } else {
                            let mut intent = self.ecs.write_storage::<WantsToUseItem>();
                            intent
                                .insert(
                                    *self.ecs.fetch::<Entity>(),
                                    WantsToUseItem {
                                        item: item_entity,
                                        target: None,
                                    },
                                )
                                .expect("Unable to insert intent");
                            newrunstate = RunState::Ticking;
                        }
                    }
                }
            }
            RunState::ShowDropItem => {
                let result = gui::drop_item_menu(self, ctx);
                match result.0 {
                    gui::ItemMenuResult::Cancel => newrunstate = RunState::AwaitingInput,
                    gui::ItemMenuResult::NoResponse => {}
                    gui::ItemMenuResult::Selected => {
                        let item_entity = result.1.unwrap();
                        let mut intent = self.ecs.write_storage::<WantsToDropItem>();
                        intent
                            .insert(
                                *self.ecs.fetch::<Entity>(),
                                WantsToDropItem { item: item_entity },
                            )
                            .expect("Unable to insert intent");
                        newrunstate = RunState::Ticking;
                    }
                }
            }
            RunState::ShowTargeting { range, item } => {
                let result = gui::ranged_target(self, ctx, range);
                match result.0 {
                    gui::ItemMenuResult::Cancel => newrunstate = RunState::AwaitingInput,
                    gui::ItemMenuResult::NoResponse => {}
                    gui::ItemMenuResult::Selected => {
                        let mut intent = self.ecs.write_storage::<WantsToUseItem>();
                        intent
                            .insert(
                                *self.ecs.fetch::<Entity>(),
                                WantsToUseItem {
                                    item,
                                    target: result.1,
                                },
                            )
                            .expect("Unable to insert intent");
                        newrunstate = RunState::Ticking;
                    }
                }
            }
            RunState::MainMenu { .. } => {
                let result = gui::main_menu(self, ctx);
                match result {
                    gui::MainMenuResult::NoSelection { selected } => {
                        newrunstate = RunState::MainMenu {
                            menu_selection: selected,
                        }
                    }
                    gui::MainMenuResult::Selected { selected } => match selected {
                        gui::MainMenuSelection::NewGame => newrunstate = RunState::PreRun,
                        gui::MainMenuSelection::LoadGame => {
                            match saveload_system::load_game(&mut self.ecs) {
                                Ok(()) => {
                                    self.ecs
                                        .write_resource::<presentation::Presentation>()
                                        .reset();
                                    newrunstate = RunState::AwaitingInput;
                                    saveload_system::delete_save();
                                }
                                Err(e) => {
                                    crate::engine::log(format!("Could not load save: {e}"));
                                    newrunstate = RunState::MainMenu {
                                        menu_selection: gui::MainMenuSelection::LoadGame,
                                    };
                                }
                            }
                        }
                        gui::MainMenuSelection::Quit => {
                            #[cfg(not(target_arch = "wasm32"))]
                            ::std::process::exit(0);
                        }
                    },
                }
            }
            RunState::SaveGame => match saveload_system::save_game(&self.ecs) {
                Ok(()) => {
                    newrunstate = RunState::MainMenu {
                        menu_selection: gui::MainMenuSelection::NewGame,
                    }
                }
                Err(e) => {
                    self.ecs
                        .write_resource::<gamelog::GameLog>()
                        .entries
                        .push(format!("Save failed: {e}"));
                    newrunstate = RunState::AwaitingInput;
                }
            },
            RunState::NextLevel => {
                self.goto_level(1);
                self.mapgen_next_state = Some(RunState::PreRun);
                newrunstate = RunState::MapGeneration;
            }
            RunState::PreviousLevel => {
                self.goto_level(-1);
                self.mapgen_next_state = Some(RunState::PreRun);
                newrunstate = RunState::MapGeneration;
            }
            RunState::ShowRemoveItem => {
                let result = gui::remove_item_menu(self, ctx);
                match result.0 {
                    gui::ItemMenuResult::Cancel => newrunstate = RunState::AwaitingInput,
                    gui::ItemMenuResult::NoResponse => {}
                    gui::ItemMenuResult::Selected => {
                        let item_entity = result.1.unwrap();
                        let mut intent = self.ecs.write_storage::<WantsToRemoveItem>();
                        intent
                            .insert(
                                *self.ecs.fetch::<Entity>(),
                                WantsToRemoveItem { item: item_entity },
                            )
                            .expect("Unable to insert intent");
                        newrunstate = RunState::Ticking;
                    }
                }
            }
            RunState::GameOver => {
                let result = gui::game_over(ctx);
                match result {
                    gui::GameOverResult::NoSelection => {}
                    gui::GameOverResult::QuitToMenu => {
                        self.game_over_cleanup();
                        newrunstate = RunState::MainMenu {
                            menu_selection: gui::MainMenuSelection::NewGame,
                        }
                    }
                }
            }
            RunState::MagicMapReveal { row } => {
                let mut map = self.ecs.fetch_mut::<Map>();
                for x in 0..map.width {
                    let idx = map.xy_idx(x as i32, row);
                    map.revealed_tiles[idx] = true;
                }
                if row == map.height - 1 {
                    newrunstate = RunState::Ticking
                } else {
                    newrunstate = RunState::MagicMapReveal { row: row + 1 }
                }
            }
            RunState::ShowCheatMenu => {
                let result = gui::show_cheat_mode(self, ctx);
                match result {
                    gui::CheatMenuResult::Cancel => newrunstate = RunState::AwaitingInput,
                    gui::CheatMenuResult::NoResponse => {}
                    gui::CheatMenuResult::TeleportToExit => {
                        self.goto_level(1);
                        self.mapgen_next_state = Some(RunState::PreRun);
                        newrunstate = RunState::MapGeneration;
                    }
                }
            }
        }

        {
            let mut runwriter = self.ecs.write_resource::<RunState>();
            *runwriter = newrunstate;
        }
        damage_system::delete_the_dead(&mut self.ecs);

        {
            let mut presentation = self.ecs.write_resource::<presentation::Presentation>();
            presentation.observe(&self.ecs);
            presentation.update(ctx.frame_time_ms / 1000.0);
        }
        let shows_world = |s: &RunState| {
            !matches!(
                s,
                RunState::MainMenu { .. } | RunState::GameOver { .. } | RunState::MapGeneration
            )
        };
        if shows_world(&started_state) && shows_world(&newrunstate) {
            lighting_system::animate(&self.ecs, ctx.frame_time_ms);
            render::render_world(&self.ecs, ctx);
        }

        let mut log = self.ecs.write_resource::<gamelog::GameLog>();
        if log.entries.len() > 200 {
            let excess = log.entries.len() - 100;
            log.entries.drain(..excess);
        }
    }
}

impl State {
    fn goto_level(&mut self, offset: i32) {
        freeze_level_entities(&mut self.ecs);

        let current_depth = self.ecs.fetch::<Map>().depth;
        self.generate_world_map(current_depth + offset, offset);

        let mut gamelog = self.ecs.fetch_mut::<gamelog::GameLog>();
        gamelog.entries.push("You change level.".to_string());
    }

    fn game_over_cleanup(&mut self) {
        self.ecs
            .write_resource::<presentation::Presentation>()
            .reset();
        let mut to_delete = Vec::new();
        for e in self.ecs.entities().join() {
            to_delete.push(e);
        }
        for del in to_delete.iter() {
            self.ecs.delete_entity(*del).expect("Deletion Failed");
        }

        {
            let player_entity = spawner::player(&mut self.ecs, 0, 0);
            let mut player_entity_writer = self.ecs.write_resource::<Entity>();
            *player_entity_writer = player_entity
        }

        self.ecs.insert(map::MasterDungeonMap::new());

        self.generate_world_map(1, 0);
    }

    fn generate_world_map(&mut self, new_depth: i32, offset: i32) {
        self.mapgen_index = 0;
        self.mapgen_timer = 0.0;
        self.mapgen_history.clear();
        let map_building_info = map::level_transition(&mut self.ecs, new_depth, offset);
        if let Some(history) = map_building_info {
            self.mapgen_history = history;
        } else {
            map::thaw_level_entities(&mut self.ecs);
        }
    }
}

fn main() -> crate::engine::BError {
    #[cfg(not(target_arch = "wasm32"))]
    unsafe {
        std::env::set_var("WINIT_UNIX_BACKEND", "x11");
    }

    let context = engine::CtxBuilder::new(80, 60)
        .with_tile_dimensions(16, 16)
        .with_title("TextBasedRoguelike")
        .with_font(include_bytes!("../resources/terminal8x8.png"), 8, 8)
        .with_scanlines(true);
    let context = render::LAYERS
        .iter()
        .fold(context, |b, &kind| b.with_layer(kind))
        .build()?;

    let mut gs = State {
        ecs: World::new(),
        mapgen_next_state: Some(RunState::MainMenu {
            menu_selection: gui::MainMenuSelection::NewGame,
        }),
        mapgen_index: 0,
        mapgen_history: Vec::new(),
        mapgen_timer: 0.0,
    };

    saveload_system::register_components(&mut gs.ecs);

    gs.ecs.register::<Attribute>();
    gs.ecs.register::<EquipmentChanged>();

    gs.ecs.insert(SimpleMarkerAllocator::<SerializeMe>::new());

    raws::load_raws();

    gs.ecs.insert(map::MasterDungeonMap::new());
    gs.ecs.insert(Map::new(1, 64, 64, "New Map"));
    gs.ecs.insert(Point::new(0, 0));
    gs.ecs.insert(crate::engine::RandomNumberGenerator::new());
    let player_entity = spawner::player(&mut gs.ecs, 0, 0);
    gs.ecs.insert(player_entity);
    gs.ecs.insert(RunState::MapGeneration {});
    gs.ecs.insert(gamelog::GameLog {
        entries: vec!["Welcome to Text Based Roguelike".to_string()],
    });
    gs.ecs.insert(particle_system::ParticleBuilder::new());
    gs.ecs.insert(lighting_system::LightingState::default());
    gs.ecs.insert(presentation::Events::default());
    gs.ecs.insert(presentation::Presentation::default());
    gs.ecs.insert(render::ViewMode::default());
    gs.ecs.insert(render::Minimap::default());
    gs.ecs.insert(render::first_person::Camera::default());
    gs.ecs.insert(rex_assets::RexAssets::new());

    gs.generate_world_map(1, 0);

    engine::main_loop(context, gs)
}
