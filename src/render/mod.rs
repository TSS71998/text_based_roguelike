use crate::RunState;
use crate::engine::{Ctx, LayerKind};
use specs::prelude::*;

pub mod first_person;
pub mod minimap;
pub mod textures;
pub mod top_down;

pub const MAP_LAYER: usize = 0;
pub const VIEW3D_LAYER: usize = 1;
pub const WORLD_LAYER: usize = 2;
pub const UI_LAYER: usize = 3;

pub const LAYERS: [LayerKind; 4] = [
    LayerKind::Simple,
    LayerKind::Pixels {
        x: FP_VIEWPORT.0,
        y: FP_VIEWPORT.1,
        w: FP_VIEWPORT.2,
        h: FP_VIEWPORT.3,
        width: VIEW3D_SIZE.0,
        height: VIEW3D_SIZE.1,
    },
    LayerKind::Fancy,
    LayerKind::Sparse,
];

pub const VIEWPORT: (i32, i32, i32, i32) = (1, 1, 48, 44);
pub const FP_VIEWPORT: (i32, i32, i32, i32) = (1, 1, 78, 44);
pub const VIEW3D_SIZE: (usize, usize) = (624, 352);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewMode {
    TopDown,
    #[default]
    FirstPerson,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Minimap {
    pub visible: bool
}

impl Default for Minimap {
    fn default() -> Self {
        Minimap { visible: true }
    }
}

impl ViewMode {
    pub fn toggled(self) -> ViewMode {
        match self {
            ViewMode::TopDown => ViewMode::FirstPerson,
            ViewMode::FirstPerson => ViewMode::TopDown,
        }
    }
}

pub fn effective_view(ecs: &World) -> ViewMode {
    let chosen = ecs.try_fetch::<ViewMode>().map(|m| *m).unwrap_or_default();
    match ecs.try_fetch::<RunState>().map(|s| *s) {
        Some(RunState::ShowTargeting { .. }) => ViewMode::TopDown,
        _ => chosen,
    }
}

pub fn clear_layers(ctx: &mut Ctx) {
    for layer in [MAP_LAYER, VIEW3D_LAYER, WORLD_LAYER, UI_LAYER] {
        ctx.set_active_console(layer);
        ctx.cls();
    }
    // Hidden until the first-person view draws this frame. Screens that skip the world
    // (main menu, game over, map generation) would otherwise show a blank, black 3D layer.
    ctx.set_layer_visible(VIEW3D_LAYER, false);
    ctx.set_active_console(UI_LAYER);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_hides_the_3d_layer() {
        let builder = crate::engine::CtxBuilder::new(80, 60)
            .with_tile_dimensions(16, 16)
            .with_font(include_bytes!("../../resources/terminal8x8.png"), 8, 8)
            .with_scanlines(true);
        let mut ctx = LAYERS.iter().fold(builder, |b, &k| b.with_layer(k)).build().unwrap();
        // A first-person frame, then a frame of a screen that doesn't draw the world.
        ctx.set_layer_visible(VIEW3D_LAYER, true);
        clear_layers(&mut ctx);
        let s = ctx.render();
        // Hidden: the old 3D area gets the CRT background glow like the rest, not plain black.
        assert_ne!(s.get(16 * 10, 16 * 10), 0, "old 3D area left black");
    }
}

pub fn render_world(ecs: &World, ctx: &mut Ctx) {
    match effective_view(ecs) {
        ViewMode::TopDown => {
            if let Some(mut cam) = ecs.try_fetch_mut::<first_person::Camera>() {
                cam.invalidate();
            }
            top_down::render(ecs, ctx);
        }
        ViewMode::FirstPerson => first_person::render(ecs, ctx),
    }
}
