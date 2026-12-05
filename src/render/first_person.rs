use crate::map::heights::{self, Cell, EYE};
use super::textures::{self, Texture, Textures, SIZE};
use super::{FP_VIEWPORT, UI_LAYER, VIEW3D_LAYER};
use crate::engine::framebuffer::{blend, pack};
use crate::engine::{font::Font, framebuffer::Framebuffer, Ctx, Direction, Point, RGB, RGBA};
use crate::presentation::{EffectKind, Presentation};
use crate::{tile_def, Door, Facing, Hidden, Map, ParticleLifetime, Position, Renderable, Theme, TileShape, TileType};
use specs::prelude::*;
use std::f32::consts::{PI, TAU};

/// Half-width of the view plane on a 384x352 view (a 66 degree field of view).
const PLANE: f32 = 0.66;
/// Half-height of the view plane, the same on every view size: a wider view sees more to
/// the sides rather than zooming in (about 94 degrees across on the 624x352 view).
const V_TAN: f32 = PLANE * 352.0 / 384.0;
const MAX_STEPS: usize = 64;
const EYE_RATE: f32 = 10.0;
const TURN_RATE: f32 = 14.0;
const OCCLUSION: f32 = 0.6;
const REMEMBERED: f32 = 0.28;
const SPRITE_MIN_LIGHT: f32 = 0.3;
const TEXT_MAX_PX: f32 = 22.0;
const TEXT_TOP_MARGIN: f32 = 10.0;

type Q3 = [u32; 3];

#[derive(Default)]
pub struct Camera {
    angle: f32,
    valid: bool,
    time: f32,
    eye: f32
}

impl Camera  {
    pub fn invalidate(&mut self) {
        self.valid = false;
    }
}

impl Theme {
    fn fade_distance(self) -> f32 {
        if self.has_sky() { 22.0 } else { 14.0 }
    }

    fn fog(self) -> u32 {
        match self {
            Theme::Town | Theme::Forest => pack(SKY_HORIZON),
            Theme::Cavern => pack(RGB::from_f32(0.06, 0.09, 0.12)),
            Theme::Dungeon => pack(RGB::from_f32(0.09, 0.065, 0.045))
        }
    }

    fn wall(self, t: &'static Textures) -> &'static Texture {
        match self {
            Theme::Town => &t.planks_wall,
            Theme::Forest => &t.hedge,
            Theme::Cavern => &t.stone,
            Theme::Dungeon => &t.brick
        }
    }

    fn step(self, t: &'static Textures) -> &'static Texture {
        match self {
            Theme::Town | Theme::Forest => &t.dirt,
            Theme::Cavern | Theme::Dungeon => &t.stone
        }
    }

    fn ground(self, t: &'static Textures) -> &'static Texture {
        match self {
            Theme::Town | Theme::Forest => &t.dirt,
            Theme::Cavern => &t.cave_floor,
            Theme::Dungeon => &t.flagstone
        }
    }
}

const SKY_TOP: RGB = RGB::from_f32(0.01, 0.02, 0.08);
const SKY_HORIZON: RGB = RGB::from_f32(0.10, 0.13, 0.28);

#[derive(Clone, Copy, PartialEq)]
enum Lit {
    Unknown,
    Remembered,
    Seen([f32; 3])
}

#[inline]
fn shade_q(c: u32, m: Q3) -> u32 {
    let r = ((((c >> 16) & 0xFF) * m[0]) >> 8).min(255);
    let g = ((((c >> 8) & 0xFF) * m[1]) >> 8).min(255);
    let b = (((c & 0xFF) * m[2]) >> 8).min(255);
    (r << 16) | (g << 8) | b
}

#[inline]
fn grey_q(c: u32, k: u32) -> u32 {
    let l = (((c >> 16) & 0xFF) * 77 + ((c >> 8) & 0xFF) * 150 + (c & 0xFF) * 29) >> 8;
    let v = ((l * k) >> 8).min(255);
    (v << 16) | (v << 8) | v
}

#[inline]
fn fog_q(c: u32, fog: u32, fade: u32) -> u32 {
    let inv = 256 - fade;
    let ch = |s: u32| (((c >> s) & 0xFF) * fade + ((fog >> s) & 0xFF) * inv) >> 8;
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

#[inline]
fn add_q(dst: u32, c: u32, k: u32) -> u32 {
    let ch = |s: u32| ((((dst >> s) & 0xFF) + ((((c >> s) & 0xFF) * k) >> 8)).min(255)) << s;
    ch(16) | ch(8) | ch(0)
}
#[inline]
fn bilerp(c00: u32, c10: u32, c01: u32, c11: u32, wu: u32, wv: u32) -> u32 {
    let top = c00 * (256 - wu) + c10 * wu;
    let bottom = c01 * (256 - wu) + c11 * wu;
    (top * (256 - wv) + bottom * wv) >> 16
}

fn fade_at(dist: f32, theme: Theme) -> u32 {
    let t = (1.0 - dist / theme.fade_distance()).clamp(0.0, 1.0);
    ((t * t * (3.0 - 2.0 * t) * 0.85 + 0.15 * t) * 256.0) as u32
}

fn to_q(l: [f32; 3]) -> Q3 {
    [(l[0] * 256.0) as u32, (l[1] * 256.0) as u32, (l[2] * 256.0) as u32]
}

#[derive(Clone, Copy)]
struct TileShade {
    floor: &'static Texture,
    ceil: Option<&'static Texture>,
    lit: Lit,
    water: bool,
    deep: bool
}

struct Corners {
    stride: usize,
    light: Vec<Q3>,
    occlusion: Vec<u32>,
    floor: Vec<Q3>
}

impl Corners {
    fn build(map: &Map, lit: &[Lit], blocks: impl Fn(usize) -> bool) -> Corners {
        let (w, h) = (map.width, map.height);
        let stride = (w + 1) as usize;
        let n = stride * (h + 1) as usize;
        let (mut light, mut occlusion, mut floor) = (Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n));
        for cy in 0..=h {
            for cx in 0..=w {
                let (mut sum, mut seen, mut walls) = ([0.0f32; 3], 0, 0);
                for  (tx, ty) in [(cx - 1, cy - 1), (cx, cy - 1), (cx - 1, cy), (cx, cy)] {
                    if tx < 0 || ty < 0 || tx >= w || ty >= h {
                        walls += 1;
                        continue;
                    }
                    let idx = map.xy_idx(tx, ty);
                    if blocks(idx) {
                        walls += 1;
                    } else if let Lit::Seen(l) = lit[idx] {
                        (0..3).for_each(|k| sum[k] += l[k]);
                        seen += 1;
                    }
                }
                let l = if seen > 0 { to_q([sum[0] / seen as f32, sum[1] / seen as f32, sum[2] / seen as f32]) } else { [0; 3] };
                let o = ((1.0 - OCCLUSION * walls as f32 / 4.0) * 256.0) as u32;
                light.push(l);
                occlusion.push(o);
                floor.push([(l[0] * o) >> 8, (l[1] * o) >> 8, (l[2] * o) >> 8]);
            }
        }
        Corners { stride, light, occlusion, floor }
    }

    fn at(&self, cx: i32, cy: i32) -> usize {
        cy as usize * self.stride + cx as usize
    }

    #[cfg(test)]
    fn floor_light(&self, tx: i32, ty: i32, wu: u32, wv: u32) -> Q3 {
        let c = self.at(tx, ty);
        let (a, b, d, e) = (self.floor[c], self.floor[c + 1], self.floor[c + self.stride], self.floor[c + self.stride + 1]);
        [bilerp(a[0], b[0], d[0], e[0], wu, wv), bilerp(a[1], b[1], d[1], e[1], wu, wv), bilerp(a[2], b[2], d[2], e[2], wu, wv)]
    }

    fn light_at(&self, x: f32, y: f32, w: i32, h: i32) -> Q3 {
        let (tx, ty) = (x.floor() as i32, y.floor() as i32);
        if tx < 0 || ty < 0 || tx >= w || ty >= h {
            return [0; 3];
        }
        let (wu, wv) = (((x - tx as f32) * 256.0) as u32, ((y - ty as f32) * 256.0) as u32);
        let c = self.at(tx, ty);
        let (a, b, d, e) = (self.light[c], self.light[c + 1], self.light[c + self.stride], self.light[c + self.stride + 1]);
        [bilerp(a[0], b[0], d[0], e[0], wu, wv), bilerp(a[1], b[1], d[1], e[1], wu, wv), bilerp(a[2], b[2], d[2], e[2], wu, wv)]
    }
}

/// Light reaching a surface `height` above the floor (Q8): full up to the standard ceiling
/// height, then falling off, so tall walls and high vaults fade into the dark instead of
/// being lit like the floor.
#[inline]
fn height_falloff(height: f32) -> u32 {
    let over = (height - 1.0).max(0.0);
    (256.0 / (1.0 + over * 0.9)) as u32
}

#[inline]
fn edge_shade(above_floor: f32, below_ceiling: f32) -> u32 {
    let near_floor = (1.0 - above_floor / 0.28).clamp(0.0, 1.0);
    let near_ceiling = (1.0 - below_ceiling / 0.2).clamp(0.0, 1.0);
    ((1.0 - 0.38 * near_floor * near_floor - 0.25 * near_ceiling * near_ceiling) * 256.0) as u32
}

struct View<'a> {
    map: &'a Map,
    lit: Vec<Lit>,
    shades: Vec<TileShade>,
    corners: Corners,
    cells: Vec<Cell>,
    theme: Theme,
    fog: u32, 
    tex: &'static Textures,
    pos: (f32, f32),
    eye: f32,
    dir: (f32, f32),
    plane: (f32, f32),
    plane_half: f32,
    angle: f32,
    time: f32
}

impl<'a> View<'a> {
    fn new(map: &'a Map, theme: Theme, pos: (f32, f32), angle: f32, time: f32) -> View<'a> {
        let lit = tile_lighting(map);
        let blocks = |idx: usize| tile_def(map.tiles[idx]).opaque || map.view_blocked.get(idx).copied().unwrap_or(false);
        let corners = Corners::build(map, &lit, blocks);
        let mut v = View {
            map,
            lit,
            shades: Vec::new(),
            corners,
            cells: area_cells(map, theme),
            theme,
            fog: theme.fog(),
            tex: textures::get(),
            pos,
            eye: 0.0,
            dir: (angle.cos(), angle.sin()),
            plane: (-angle.sin() * PLANE, angle.cos() * PLANE),
            plane_half: PLANE,
            angle,
            time,
        };
        v.eye = v.floor_at(pos) + EYE;
        v.shades = (0..map.tiles.len())
            .map(|i| {
                let tile = map.tiles[i];
                TileShade {
                    floor: v.floor_texture(i),
                    ceil: v.ceiling_texture(tile),
                    lit: v.lit[i],
                    water: matches!(tile, TileType::ShallowWater | TileType::DeepWater),
                    deep: tile == TileType::DeepWater
                }
            })
            .collect();
        v
    }

    fn aim(&mut self, angle: f32, w: usize, h: usize) {
        self.angle = angle;
        self.plane_half = V_TAN * w as f32 / h as f32;
        self.dir = (angle.cos(), angle.sin());
        self.plane = (-angle.sin() * self.plane_half, angle.cos() * self.plane_half);
    }

    fn idx(&self, x: i32, y: i32) -> Option<usize> {
        (x >= 0 && y >= 0 && x < self.map.width && y < self.map.height).then(|| self.map.xy_idx(x, y))
    }

    fn door(&self, idx: usize) -> bool {
        self.map.view_blocked.get(idx).copied().unwrap_or(false) && !tile_def(self.map.tiles[idx]).opaque
    }

    fn solid(&self, idx: usize) -> bool {
        !self.theme.has_sky() && (tile_def(self.map.tiles[idx]).opaque || self.map.view_blocked.get(idx).copied().unwrap_or(false))
    }

    fn floor_at(&self, (x, y): (f32, f32)) -> f32 {
        self.idx(x.floor() as i32, y.floor() as i32).map_or(0.0, |i| self.cells[i].floor)
    }

    fn wall_texture(&self, idx: usize, step: bool) -> &'static Texture {
        let t = self.tex;
        if self.door(idx) {
            &t.door
        } else if tile_def(self.map.tiles[idx]).shape == TileShape::Column {
            &t.stone
        } else if step && !tile_def(self.map.tiles[idx]).opaque {
            self.theme.step(t)
        } else {
            self.theme.wall(t)
        }
    }

    fn floor_texture(&self, idx: usize) -> &'static Texture {
        let t = self.tex;
        match self.map.tiles[idx] {
            _ if self.theme.has_sky() && (tile_def(self.map.tiles[idx]).opaque || self.door(idx)) => self.theme.wall(t),
            TileType::Road => &t.cobble,
            TileType::Grass => &t.grass,
            TileType::ShallowWater | TileType::DeepWater => &t.water,
            TileType::WoodFloor | TileType::Bridge => &t.planks_floor,
            TileType::Gravel => &t.gravel,
            TileType::DownStairs => &t.stairs_down,
            TileType::UpStairs => &t.stairs_up,
            _ => self.theme.ground(t)
        }
    }

    fn ceiling_texture(&self, tile: TileType) -> Option<&'static Texture> {
        match self.theme {
            Theme::Town if tile == TileType::WoodFloor => Some(&self.tex.planks_floor),
            Theme::Town | Theme::Forest => None,
            Theme::Cavern => Some(&self.tex.ceiling_cave),
            Theme::Dungeon => Some(&self.tex.ceiling_stone),
        }
    }
}

fn area_cells(map: &Map, theme: Theme) -> Vec<Cell> {
    let mut cells = if map.cells.len() == map.tiles.len() { map.cells.clone() } else { heights::build(map, theme) };
    if theme.has_sky() {
        for (i, blocked) in map.view_blocked.iter().enumerate() {
            if *blocked && !tile_def(map.tiles[i]).opaque {
                cells[i] = heights::closed_door(map, &cells, i);
            }
        }
    }
    cells
}

fn tile_lighting(map: &Map) -> Vec<Lit> {
    (0..map.tiles.len())
        .map(|i| {
            if !map.revealed_tiles.get(i).copied().unwrap_or(false) {
                Lit::Unknown
            } else if !map.visible_tiles.get(i).copied().unwrap_or(false) {
                Lit::Remembered
            } else if map.outdoors {
                Lit::Seen([1.0, 1.0, 1.0])
            } else {
                let l = map.light.get(i).copied().unwrap_or(RGB::from_f32(1.0, 1.0, 1.0));
                Lit::Seen([l.r, l.g, l.b])
            }
        })
        .collect()
}

pub fn render(ecs: &World, ctx: &mut Ctx) {
    let dt = (ctx.frame_time_ms / 1000.0).clamp(0.0, 0.1);
    let player = *ecs.fetch::<Entity>();
    let logical = *ecs.fetch::<Point>();
    let facing = ecs.read_storage::<Facing>().get(player).map_or(Direction::North, |f| f.dir);
    let presentation = ecs.try_fetch::<Presentation>();
    let visual = presentation.as_ref().and_then(|p| p.visual_pos(player)).unwrap_or((logical.x as f32, logical.y as f32));

    let map = ecs.fetch::<Map>();
    let target = facing.angle();
    let mut view = View::new(&map, Theme::for_depth(map.depth), (visual.0 + 0.5, visual.1 + 0.5), target, 0.0);

    if let Some(mut c) = ecs.try_fetch_mut::<Camera>() {
        if !c.valid {
            c.angle = target;
            c.eye = view.eye;
            c.valid = true;
        }
        let diff = (target - c.angle + PI).rem_euclid(TAU) - PI;
        c.angle += diff * (1.0 - (-TURN_RATE * dt).exp());
        if (target - c.angle).abs() < 1e-3 {
            c.angle = target;
        }
        c.eye += (view.eye - c.eye) * (1.0 - (-EYE_RATE * dt).exp());
        c.time += dt;
        view.angle = c.angle;
        view.eye = c.eye;
        view.time = c.time;
    }

    if let Some((fb, font)) = ctx.pixels_and_font(VIEW3D_LAYER) {
        view.aim(view.angle, fb.width, fb.height);
        let zbuf = draw_world(&view, fb);
        let billboards = collect_billboards(&view, ecs, presentation.as_deref(), player, fb.width as f32);
        draw_shadows(&view, fb, &zbuf, &billboards);
        draw_billboards(&view, fb, font, &zbuf, &billboards);
        if ecs.try_fetch::<super::Minimap>().is_none_or(|m| m.visible) {
            super::minimap::draw(ecs, fb, facing);
        }
    }
    drop(presentation);
    ctx.set_layer_visible(VIEW3D_LAYER, true);
    draw_overlay(ctx, facing);
}

fn projection(fb: &Framebuffer) -> f32 {
    (fb.width as f32 / 2.0) / V_TAN
}

fn draw_world(v: &View, fb: &mut Framebuffer) -> Vec<f32> {
    let (w, h) = (fb.width, fb.height);
    let horizon = h / 2;
    let sky = v.theme.has_sky().then(|| (sky_columns(v, w), (0..horizon).map(|y| sky_gradient(y, horizon)).collect::<Vec<_>>()));
    let mut pixels = vec![0u32; w * h];
    let mut depths = vec![f32::MAX; w * h];
    let frame = Frame::new(v, fb);
    for (x, (col, dcol)) in pixels.chunks_exact_mut(h).zip(depths.chunks_exact_mut(h)).enumerate() {
        if let Some((cols, rows)) = &sky {
            for (y, p) in col[..horizon].iter_mut().enumerate() {
                *p = sky_pixel(cols, rows[y], x, y);
            }
        }
        draw_column(v, col, dcol, &frame, x);
    }
    let mut depth = vec![0.0; w * h];
    transpose(&pixels, &mut fb.pixels, w, h);
    transpose(&depths, &mut depth, w, h);
    depth
}

fn transpose<T: Copy>(src: &[T], dst: &mut [T], w: usize, h: usize) {
    const B: usize = 16;
    for x0 in (0..w).step_by(B) {
        for y0 in (0..h).step_by(B) {
            for x in x0..(x0 + B).min(w) {
                for y in y0..(y0 + B).min(h) {
                    dst[y * w + x] = src[x * h + y];
                }
            }
        }
    }
}

const FADE_RES: f32 = 16.0;

struct Frame {
    w: usize,
    h: usize,
    proj: f32,
    horizon: f32,
    inv_row: Vec<f32>,
    fades: Vec<u32>,
    flow: (usize, usize),
    straight: u32,
}

impl Frame {
    fn new(v: &View, fb: &Framebuffer) -> Frame {
        let (w, h) = (fb.width, fb.height);
        let horizon = (h / 2) as f32;
        let steps = (v.theme.fade_distance() * FADE_RES) as usize + 2;
        Frame {
            w,
            h,
            proj: projection(fb),
            horizon,
            inv_row: (0..h).map(|y| 1.0 / (y as f32 + 0.5 - horizon)).collect(),
            fades: (0..steps).map(|i| fade_at(i as f32 / FADE_RES, v.theme)).collect(),
            flow: ((v.time * 6.0) as usize, (v.time * 3.0) as usize),
            straight: ((1.0 - OCCLUSION * 0.5) * 256.0) as u32,
        }
    }

    #[inline]
    fn fade(&self, dist: f32) -> u32 {
        self.fades[((dist * FADE_RES) as usize).min(self.fades.len() - 1)]
    }

    #[inline]
    fn y_of(&self, v: &View, z: f32, d: f32) -> f32 {
        self.horizon + self.proj * (v.eye - z) / d
    }

    #[inline]
    fn rows(&self, a: f32, b: f32) -> std::ops::Range<usize> {
        let clamp = |y: f32| (y - 0.5).ceil().clamp(0.0, self.h as f32) as usize;
        clamp(a)..clamp(b).max(clamp(a))
    }
}

struct Dda {
    pos: (f32, f32),
    ray: (f32, f32),
    mx: i32,
    my: i32,
    sx: i32,
    sy: i32,
    ddx: f32,
    ddy: f32,
    side_x: f32,
    side_y: f32,
}

struct Crossing {
    /// Distance along the view direction (no fisheye).
    dist: f32,
    /// 0 = a vertical (east/west) boundary, 1 = a horizontal (north/south) one.
    side: u8,
    mx: i32,
    my: i32,
    /// Where along the boundary the ray crossed, 0..1, oriented so textures aren't mirrored.
    along: f32,
    /// The boundary's two end corners (tile-corner coordinates), and where between them.
    edge: ((i32, i32), (i32, i32)),
    edge_t: f32,
}

impl Dda {
    fn new(pos: (f32, f32), ray: (f32, f32)) -> Dda {
        let (px, py) = pos;
        let (mx, my) = (px.floor() as i32, py.floor() as i32);
        let (ddx, ddy) = ((1.0 / ray.0).abs(), (1.0 / ray.1).abs());
        let (sx, side_x) = if ray.0 < 0.0 { (-1, (px - mx as f32) * ddx) } else { (1, (mx as f32 + 1.0 - px) * ddx) };
        let (sy, side_y) = if ray.1 < 0.0 { (-1, (py - my as f32) * ddy) } else { (1, (my as f32 + 1.0 - py) * ddy) };
        Dda { pos, ray, mx, my, sx, sy, ddx, ddy, side_x, side_y }
    }

    fn next(&mut self) -> Crossing {
        let side = if self.side_x < self.side_y {
            self.side_x += self.ddx;
            self.mx += self.sx;
            0
        } else {
            self.side_y += self.ddy;
            self.my += self.sy;
            1
        };
        let (mx, my) = (self.mx, self.my);
        let dist = if side == 0 { self.side_x - self.ddx } else { self.side_y - self.ddy }.max(0.01);
        let mut along = if side == 0 { self.pos.1 + dist * self.ray.1 } else { self.pos.0 + dist * self.ray.0 };
        along -= along.floor();
        let edge_t = along;
        // The boundary is the new tile's edge facing the camera.
        let edge = if side == 0 {
            let fx = if self.sx > 0 { mx } else { mx + 1 };
            ((fx, my), (fx, my + 1))
        } else {
            let fy = if self.sy > 0 { my } else { my + 1 };
            ((mx, fy), (mx + 1, fy))
        };
        if (side == 0 && self.ray.0 < 0.0) || (side == 1 && self.ray.1 > 0.0) {
            along = 1.0 - along;
        }
        Crossing { dist, side, mx, my, along, edge, edge_t }
    }
}

/// Roof edges: where a roofed tile meets open sky, the wall above its ceiling is this tall.
const ROOF: f32 = 0.25;


/// Draws column `x` into `col` (its pixels, top to bottom) and `dcol` (their depths).
fn draw_column(v: &View, col: &mut [u32], dcol: &mut [f32], f: &Frame, x: usize) {
    let cam = 2.0 * (x as f32 + 0.5) / f.w as f32 - 1.0;
    let ray = (v.dir.0 + v.plane.0 * cam, v.dir.1 + v.plane.1 * cam);
    let mut dda = Dda::new(v.pos, ray);
    let Some(mut cell) = v.idx(dda.mx, dda.my) else { return };
    let (mut top, mut bottom) = (0.0f32, f.h as f32);
    let mut near = 0.0f32;
    let mw = v.map.width as usize;

    for _ in 0..MAX_STEPS {
        let cross = dda.next();
        let far = cross.dist;
        let here = v.cells[cell];
        let (cx, cy) = ((cell % mw) as i32, (cell / mw) as i32);

        // This tile's floor, from where the ray leaves it to where it entered.
        if v.eye > here.floor {
            let k = f.proj * (v.eye - here.floor);
            let y_far = f.horizon + k / far;
            let y_near = if near > 0.0 { f.horizon + k / near } else { f32::INFINITY };
            flat_span(v, f, col, dcol, cell, (cx, cy), ray, k, f.rows(y_far.max(top), y_near.min(bottom)), false);
            bottom = bottom.min(y_far);
        }
        // And its ceiling.
        if here.ceil > v.eye && here.ceil.is_finite() {
            let k = f.proj * (here.ceil - v.eye);
            let y_far = f.horizon - k / far;
            let y_near = if near > 0.0 { f.horizon - k / near } else { f32::NEG_INFINITY };
            flat_span(v, f, col, dcol, cell, (cx, cy), ray, -k, f.rows(y_near.max(top), y_far.min(bottom)), true);
            top = top.max(y_far);
        }
        if top >= bottom {
            return;
        }

        // The boundary into the next tile.
        let Some(next) = v.idx(cross.mx, cross.my) else { return };
        if v.lit[next] == Lit::Unknown {
            return;
        }
        let there = v.cells[next];
        if v.solid(next) {
            let span = (top, bottom);
            draw_wall(v, col, dcol, f, &cross, next, v.wall_texture(next, false), span, (here.floor, here.ceil), here.floor);
            return;
        }
        if there.floor > here.floor {
            // Riser of a step up (or the side of a block under the sky).
            let y_step = f.y_of(v, there.floor, far);
            let span = (y_step.max(top), f.y_of(v, here.floor, far).min(bottom));
            draw_wall(v, col, dcol, f, &cross, next, v.wall_texture(next, true), span, (here.floor, f32::INFINITY), here.floor);
            bottom = bottom.min(y_step);
        }
        if there.ceil < here.ceil {
            // Wall above a lower ceiling (a roof edge, if this tile is open to the sky).
            let upper = if here.ceil.is_finite() { here.ceil } else { there.ceil + ROOF };
            let y_drop = f.y_of(v, there.ceil, far);
            let span = (f.y_of(v, upper, far).max(top), y_drop.min(bottom));
            let corner = if here.ceil.is_finite() { here.ceil } else { f32::INFINITY };
            draw_wall(v, col, dcol, f, &cross, next, v.wall_texture(next, false), span, (f32::NEG_INFINITY, corner), here.floor);
            top = top.max(y_drop);
        }
        if top >= bottom {
            return;
        }
        cell = next;
        near = far;
    }
}

/// Draws one tile's floor (or ceiling) into the rows `rows` of a column. What is the same
/// across the tile (its texture, how it is lit, the light at its four corners) is worked out
/// once here, so the per-pixel loop only finds the texel and blends the light: this is the
/// hottest loop in the renderer. `k` turns a row into a distance (`k * inv_row[y]`).
#[allow(clippy::too_many_arguments)]
fn flat_span(v: &View, f: &Frame, col: &mut [u32], dcol: &mut [f32], cell: usize, (cx, cy): (i32, i32), ray: (f32, f32), k: f32, rows: std::ops::Range<usize>, ceiling: bool) {
    let s = &v.shades[cell];
    let tex = match (ceiling, s.ceil) {
        (false, _) => s.floor,
        (true, Some(t)) => t,
        (true, None) => return
    };
    let flow = if s.water && !ceiling { f.flow } else { (0, 0) };
    let deep = s.deep && !ceiling;
    let (fade_scale, dim) = if ceiling {
        let c = v.cells[cell];
        (205, height_falloff(c.ceil - c.floor))
    } else {
        (256, 256)
    };
    let c = v.corners.at(cx, cy);
    let corners = [c, c + 1, c + v.corners.stride, c + v.corners.stride + 1];
    let origin = (v.pos.0 - cx as f32, v.pos.1 - cy as f32);
    let span = Span { f, col: &mut col[rows.clone()], dcol: &mut dcol[rows.clone()], inv: &f.inv_row[rows], k, origin, ray, tex, flow, fade_scale };
    match s.lit {
        Lit::Unknown => span.fill(|_, _, _, _| 0),
        Lit::Remembered => {
            let grey = corners.map(|i| (REMEMBERED * ((v.corners.occlusion[i] * dim) >> 8) as f32) as u32);
            span.fill(|texel, wu, wv, fade| fog_q(grey_q(texel, bilerp(grey[0], grey[1], grey[2], grey[3], wu, wv)), v.fog, fade))
        }
        Lit::Seen(_) => {
            let light = corners.map(|i| v.corners.floor[i].map(|l| (l * dim) >> 8));
            let at = move |ch: usize, wu: u32, wv: u32| bilerp(light[0][ch], light[1][ch], light[2][ch], light[3][ch], wu, wv);
            if deep {
                span.fill(|texel, wu, wv, fade| shade_q(fog_q(shade_q(texel, [at(0, wu, wv), at(1, wu, wv), at(2, wu, wv)]), v.fog, fade), [154, 154, 192]))
            } else {
                span.fill(|texel, wu, wv, fade| fog_q(shade_q(texel, [at(0, wu, wv), at(1, wu, wv), at(2, wu, wv)]), v.fog, fade))
            }
        }
    }
}

/// The rows of one floor or ceiling strip, and what is needed to texture them.
struct Span<'a> {
    f: &'a Frame,
    col: &'a mut [u32],
    dcol: &'a mut [f32],
    inv: &'a [f32],
    k: f32,
    /// Camera position relative to the tile's corner.
    origin: (f32, f32),
    ray: (f32, f32),
    tex: &'a Texture,
    flow: (usize, usize),
    /// Distance fade multiplier (1/256ths): ceilings fade a little sooner.
    fade_scale: u32,
}

impl Span<'_> {
    /// Fills the strip: `pixel(texel, wu, wv, fade)` gives each pixel's colour from its texel,
    /// its position in the tile (`wu, wv` in 1/256ths) and its distance fade.
    #[inline(always)]
    fn fill(self, pixel: impl Fn(u32, u32, u32, u32) -> u32) {
        for ((p, depth), inv) in self.col.iter_mut().zip(self.dcol.iter_mut()).zip(self.inv) {
            let d = self.k * inv;
            *depth = d;
            // One conversion per axis: 1/256ths of the tile, for both the texel and the blend.
            let wu = ((self.origin.0 + self.ray.0 * d).clamp(0.0, 0.999) * 256.0) as u32;
            let wv = ((self.origin.1 + self.ray.1 * d).clamp(0.0, 0.999) * 256.0) as u32;
            let texel = self.tex.at(((wu as usize * SIZE) >> 8) + self.flow.0, ((wv as usize * SIZE) >> 8) + self.flow.1);
            let fade = (self.f.fade(d) * self.fade_scale) >> 8;
            *p = pixel(texel, wu, wv, fade);
        }
    }
}

/// A wall face on the boundary just crossed, belonging to tile `idx`, drawn into the rows
/// `span` of the column. Its texture is pinned to world heights, so faces line up across
/// tiles. `corners` = (height of a floor it meets, height of a ceiling it meets), for the
/// darkening in those corners (infinite where there is none). `base` = the floor height on the
/// camera's side, for the fall-off of light with height.
#[allow(clippy::too_many_arguments)]
fn draw_wall(v: &View, col: &mut [u32], dcol: &mut [f32], f: &Frame, cross: &Crossing, idx: usize, tex: &Texture, span: (f32, f32), corners: (f32, f32), base: f32) {
    let rows = f.rows(span.0, span.1);
    if rows.is_empty() {
        return;
    }
    let d = cross.dist;
    let fade = f.fade(d);
    let side = if cross.side == 1 { 200 } else { 256 };
    let lit = v.lit[idx];

    // Light blended along the face between its two corners; inside corners darker.
    let (c0, c1) = (v.corners.at(cross.edge.0 .0, cross.edge.0 .1), v.corners.at(cross.edge.1 .0, cross.edge.1 .1));
    let (l0, l1) = (v.corners.light[c0], v.corners.light[c1]);
    let wt = (cross.edge_t * 256.0) as u32;
    let mix = |a: u32, b: u32| (a * (256 - wt) + b * wt) >> 8;
    let occ = mix(v.corners.occlusion[c0], v.corners.occlusion[c1]);
    let corner_dark = ((occ * 256 / f.straight).min(256) * side) >> 8;
    let mut light = [mix(l0[0], l1[0]), mix(l0[1], l1[1]), mix(l0[2], l1[2])];
    if let (true, Lit::Seen(l)) = (light == [0; 3], lit) {
        light = to_q(l); // seen wall with no visible floor beside it: use its own light
    }
    let light = light.map(|c| (c * corner_dark) >> 8);

    let u = (cross.along * SIZE as f32) as usize;
    let dz = d / f.proj; // height change per pixel row
    for y in rows {
        let z = v.eye - (y as f32 + 0.5 - f.horizon) * dz;
        let row = (((-z).rem_euclid(1.0) * SIZE as f32) as usize).min(SIZE - 1);
        let texel = tex.at(u, row);
        let k = (edge_shade(z - corners.0, corners.1 - z) * height_falloff(z - base)) >> 8;
        col[y] = match lit {
            Lit::Unknown => 0,
            Lit::Remembered => fog_q(grey_q(texel, (REMEMBERED * ((k * corner_dark) >> 8) as f32) as u32), v.fog, fade),
            Lit::Seen(_) => fog_q(shade_q(texel, light.map(|c| (c * k) >> 8)), v.fog, fade),
        };
        dcol[y] = d;
    }
}

fn sky_columns(v: &View, w: usize) -> Vec<f32> {
    (0..w).map(|x| v.angle + ((2.0 * x as f32 / w as f32 - 1.0) * v.plane_half).atan()).collect()
}

fn sky_gradient(y: usize, horizon: usize) -> u32 {
    let t = y as f32 / horizon as f32; // 0 at the top, 1 at the horizon
    pack(SKY_TOP.lerp(SKY_HORIZON, t * t))
}

fn sky_pixel(cols: &[f32], base: u32, x: usize, y: usize) -> u32 {
    // Stars fixed to headings: 2048 slots around the horizon.
    let slot = ((cols[x] / TAU).rem_euclid(1.0) * 2048.0) as u32;
    let h = slot.wrapping_mul(0x9E37_79B9) ^ (y as u32).wrapping_mul(0x85EB_CA6B);
    let h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    if (h >> 20) & 0x3FF < 2 {
        let b = 140 + (h & 0x7F);
        (b << 16) | (b << 8) | b
    } else {
        base
    }
}

fn project(v: &View, point: (f32, f32), width: f32) -> Option<(f32, f32)> {
    let (rx, ry) = (point.0 - v.pos.0, point.1 - v.pos.1);
    let inv_det = 1.0 / (v.plane.0 * v.dir.1 - v.dir.0 * v.plane.1);
    let across = inv_det * (v.dir.1 * rx - v.dir.0 * ry);
    let depth = inv_det * (-v.plane.1 * rx + v.plane.0 * ry);
    (depth >= 0.2).then(|| (depth, (width / 2.0) * (1.0 + across / depth)))
}

enum BillboardKind {
    Sprite { glyph: u16, color: RGB, item: bool, flash: f32, bob: f32 },
    Particle { glyph: u16, fg: RGB, glow: RGB, alpha: f32 },
    Ghost { glyph: u16, fg: RGB, progress: f32 },
    Text { text: String, color: RGB, progress: f32 }
}

struct Billboard {
    depth: f32,
    screen_x: f32,
    world: (f32, f32),
    floor: f32,
    kind: BillboardKind
}

fn collect_billboards(v: &View, ecs: &World, presentation: Option<&Presentation>, player: Entity, width: f32) -> Vec<Billboard> {
    let entities = ecs.entities();
    let positions = ecs.read_storage::<Position>();
    let renderables = ecs.read_storage::<Renderable>();
    let hidden = ecs.read_storage::<Hidden>();
    let doors = ecs.read_storage::<Door>();
    let particles = ecs.read_storage::<ParticleLifetime>();
    let visible = |x: i32, y: i32| v.idx(x, y).is_some_and(|i| v.map.visible_tiles.get(i).copied().unwrap_or(false));

    let mut out = Vec::new();
    for (e, pos, r, _, _) in (&entities, &positions, &renderables, !&hidden, !&doors).join() {
        if e == player || !visible(pos.x, pos.y) {
            continue;
        }
        let (sx, sy) = presentation.and_then(|p| p.visual_pos(e)).unwrap_or((pos.x as f32, pos.y as f32));
        let world = (sx + 0.5, sy + 0.5);
        let Some((depth, screen_x)) = project(v, world, width) else { continue };
        let kind = match particles.get(e) {
            Some(life) => BillboardKind::Particle {
                glyph: r.glyph,
                fg: r.fg,
                glow: r.bg,
                alpha: (life.lifetime_ms / 150.0).clamp(0.0, 1.0)
            },
            None => BillboardKind::Sprite {
                glyph: r.glyph,
                color: r.fg,
                item: r.render_order >= 2,
                flash: presentation.map_or(0.0, |p| p.flash(e)),
                bob: (v.time * 2.6 + e.id() as f32 * 1.7).sin()
            }
        };
        out.push(Billboard { depth, screen_x, world, floor: v.floor_at(world), kind });
    }

    if let Some(p) = presentation {
        for effect in p.effects() {
            if !visible(effect.x.round() as i32, effect.y.round() as i32) {
                continue;
            }
            let world = (effect.x + 0.5, effect.y + 0.5);
            let Some((depth, screen_x)) = project(v, world, width) else { continue };
            let progress = effect.progress();
            let kind = match &effect.kind {
                EffectKind::Ghost { glyph, fg, .. } => BillboardKind::Ghost { glyph: *glyph, fg: *fg, progress },
                EffectKind::Text { text, color } => BillboardKind::Text { text: text.clone(), color: *color, progress },
            };
            out.push(Billboard { depth, screen_x, world, floor: v.floor_at(world), kind });
        }
    }
    out.sort_by(|a, b| b.depth.total_cmp(&a.depth));
    out
}

fn draw_shadows(v: &View, fb: &mut Framebuffer, zbuf: &[f32], billboards: &[Billboard]) {
    let (w, h) = (fb.width as i32, fb.height as i32);
    let proj = projection(fb);
    let horizon = h as f32 / 2.0;
    for b in billboards {
        let BillboardKind::Sprite { item, .. } = b.kind else { continue };
        let radius = if item { 0.18 } else { 0.3 };
        let d = b.depth;
        let k = proj * (v.eye - b.floor);
        if d - radius < 0.25 || k <= 1.0 {
            continue;
        }
        
        let (y_far, y_near) = (horizon + k / (d + radius), horizon + k / (d - radius));
        let y_mid = horizon + k / d;
        let half_w = proj * radius / d;
        let (x0, x1) = ((b.screen_x - half_w).max(0.0) as i32, ((b.screen_x + half_w).ceil() as i32).min(w));
        let (y0, y1) = (y_far.max(0.0) as i32, (y_near.ceil() as i32).min(h));
        for y in y0..y1 {
            let fy = y as f32 + 0.5;
            let t = if fy < y_mid { (y_mid - fy) / (y_mid - y_far) } else { (fy - y_mid) / (y_near - y_mid) };
            for x in x0..x1 {
                let i = (y * w + x) as usize;
                if (zbuf[i] - d).abs() > radius + 0.15 {
                     continue;
                 }
                let dx = (x as f32 + 0.5 - b.screen_x) / half_w;
                let e = 1.0 - (dx * dx + t * t);
                if e > 0.0 {
                    let keep = 256 - (e.min(1.0) * 0.55 * 256.0) as u32;
                    fb.pixels[i] = shade_q(fb.pixels[i], [keep; 3]);
                }
            }
        }
    }
}

fn draw_billboards(v: &View, fb: &mut Framebuffer, font: &Font, zbuf: &[f32], billboards: &[Billboard]) {
    let proj = projection(fb);
    let horizon = fb.height as f32 / 2.0;
    let (mw, mh) = (v.map.width, v.map.height);
    let at_height = |b: &Billboard, height: f32| horizon + proj * (v.eye - b.floor - height) / b.depth;

    for b in billboards {
        let d = b.depth;
        let fade = fade_at(d, v.theme);
        let light = v.corners.light_at(b.world.0, b.world.1, mw, mh).map(|c| c.max((SPRITE_MIN_LIGHT * 256.0) as u32));
        match &b.kind {
            BillboardKind::Sprite { glyph, color, item, flash, bob } => {
                let size = proj * if *item { 0.38 } else { 0.72 } / d;
                let lift = if *item { 0.0 } else { (bob * 0.5 + 0.5) * 0.025 };
                // Glyphs leave their bottom pixel row empty: sink by one row so feet touch the floor.
                let bottom = at_height(b, lift) + size / font.glyph_h as f32;
                let base = shade_q(pack(*color), light);
                let base = pack(crate::engine::framebuffer::unpack(base).lerp(RGB::from_f32(1.0, 1.0, 1.0), *flash));
                glyph_billboard(fb, font, zbuf, d, b.screen_x, bottom - size, size, size, *glyph, |gy| {
                    // A little darker towards the feet, for volume; then into the fog.
                    let k = 205 + (60 * (8 - gy.min(8)) / 8) as u32;
                    (fog_q(shade_q(base, [k; 3]), v.fog, fade), 256)
                });
            }
            BillboardKind::Particle { glyph, fg, glow, alpha } => {
                let size = proj * 0.32 / d;
                let centre = at_height(b, 0.45);
                let a = (*alpha * 256.0) as u32;
                glow_disc(fb, zbuf, d, b.screen_x, centre, size * 0.9, pack(*glow), a * 3 / 4);
                glyph_billboard(fb, font, zbuf, d, b.screen_x, centre - size / 2.0, size, size, *glyph, |_| (pack(*fg), a));
            }
            BillboardKind::Ghost { glyph, fg, progress } => {
                let size = proj * 0.72 / d;
                let bottom = at_height(b, progress * 0.35);
                let a = ((1.0 - progress) * 200.0) as u32;
                let c = fog_q(shade_q(pack(*fg), light), v.fog, fade);
                glyph_billboard(fb, font, zbuf, d, b.screen_x, bottom - size, size, size, *glyph, |_| (c, a));
            }
            BillboardKind::Text { text, color, progress } => {
                let n = text.chars().count();
                let (size, centre_x, top) = text_layout(d, b.screen_x, *progress, n, proj, at_height(b, 0.85), fb.width as f32);
                let a = ((1.0 - progress * progress) * 256.0) as u32;
                let c = pack(*color);
                for (i, ch) in text.chars().enumerate() {
                    let cx = centre_x + (i as f32 - (n as f32 - 1.0) / 2.0) * size * 0.8;
                    // Text is a label, not part of the scene: drawn over walls (depth 0).
                    glyph_billboard(fb, font, zbuf, 0.0, cx, top, size, size, crate::engine::to_cp437(ch), |_| (c, a));
                }
            }
        }
    }
}

fn text_layout(d: f32, screen_x: f32, progress: f32, chars: usize, proj: f32, head_y: f32, width: f32) -> (f32, f32, f32) {
    let size = (proj * 0.24 / d).min(TEXT_MAX_PX);
    let rise = (proj * 0.45 / d).min(size * 1.5);
    // Bottom edge at the start: head height (0.85 tiles up), pushed down if the full rise
    // would end above the margin.
    let start = head_y.max(TEXT_TOP_MARGIN + size + rise);
    let top = start - rise * progress - size;
    let half = chars as f32 * size * 0.8 / 2.0;
    let centre_x = if 2.0 * half >= width { width / 2.0 } else { screen_x.clamp(half, width - half) };
    (size, centre_x, top)
}

#[allow(clippy::too_many_arguments)]
fn glyph_billboard(fb: &mut Framebuffer, font: &Font, zbuf: &[f32], depth: f32, centre_x: f32, top: f32, w: f32, h: f32, glyph: u16, style: impl Fn(usize) -> (u32, u32)) {
    let (fw, fh) = (fb.width as i32, fb.height as i32);
    let left = centre_x - w / 2.0;
    let (x0, x1) = (left.max(0.0) as i32, ((left + w).ceil() as i32).min(fw));
    let (y0, y1) = (top.max(0.0) as i32, ((top + h).ceil() as i32).min(fh));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let (gw, gh) = (font.glyph_w, font.glyph_h);
    let mask = font.glyph_mask(glyph);
    for y in y0..y1 {
        let gy = (((y as f32 + 0.5 - top) / h) * gh as f32) as usize;
        if gy >= gh {
            continue;
        }
        let (color, alpha) = style(gy);
        if alpha == 0 {
            continue;
        }
        for x in x0..x1 {
            let i = (y * fw + x) as usize;
            if depth >= zbuf[i] {
                continue;
            }
            let gx = (((x as f32 + 0.5 - left) / w) * gw as f32) as usize;
            if gx < gw && mask[gy * gw + gx] {
                let p = &mut fb.pixels[i];
                *p = if alpha >= 256 { color } else { blend(*p, color, alpha as f32 / 256.0) };
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn glow_disc(fb: &mut Framebuffer, zbuf: &[f32], depth: f32, cx: f32, cy: f32, radius: f32, color: u32, strength: u32) {
    let (fw, fh) = (fb.width as i32, fb.height as i32);
    let (x0, x1) = ((cx - radius).max(0.0) as i32, ((cx + radius).ceil() as i32).min(fw));
    let (y0, y1) = ((cy - radius).max(0.0) as i32, ((cy + radius).ceil() as i32).min(fh));
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * fw + x) as usize;
            if depth >= zbuf[i] {
                continue;
            }
            let (dx, dy) = ((x as f32 + 0.5 - cx) / radius, (y as f32 + 0.5 - cy) / radius);
            let e = 1.0 - (dx * dx + dy * dy);
            if e > 0.0 {
                let p = &mut fb.pixels[i];
                *p = add_q(*p, color, (e * e * strength as f32) as u32);
            }
        }
    }
}

fn draw_overlay(ctx: &mut Ctx, facing: Direction) {
    ctx.set_active_console(UI_LAYER);
    let (vx, vy, vw, vh) = FP_VIEWPORT;
    let bg = RGBA::from_f32(0.0, 0.0, 0.0, 0.55);
    let heading = format!(" {} ", facing.name());
    ctx.print_color(vx + (vw - heading.len() as i32) / 2, vy, RGB::from_f32(1.0, 0.85, 0.3), bg, &heading);
    let help = " Tab map  M minimap  \u{2191}\u{2193} step  \u{2190}\u{2192} turn  Q/E strafe ";
    let len = help.chars().count() as i32;
    ctx.print_color(vx + (vw - len) / 2, vy + vh - 1, RGB::from_f32(0.7, 0.7, 0.7), bg, help);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_map() -> Map {
        // 10x10 room: walls round the edge, one pillar, a door at (5, 2).
        let mut map = Map::new(4, 10, 10, "test");
        for y in 1..9 {
            for x in 1..9 {
                let idx = map.xy_idx(x, y);
                map.tiles[idx] = TileType::Floor;
            }
        }
        let pillar = map.xy_idx(5, 7);
        map.tiles[pillar] = TileType::Wall;
        let door = map.xy_idx(5, 2);
        map.view_blocked[door] = true;
        for i in 0..100 {
            map.revealed_tiles[i] = true;
            map.visible_tiles[i] = true;
        }
        map
    }

    fn view(map: &Map, pos: (f32, f32), facing: Direction) -> View<'_> {
        View::new(map, Theme::Dungeon, pos, facing.angle(), 0.0)
    }

    /// Walks a ray to the first solid tile: (the crossing into it, its index).
    fn first_wall(v: &View, ray: (f32, f32)) -> (Crossing, usize) {
        let mut dda = Dda::new(v.pos, ray);
        loop {
            let c = dda.next();
            let idx = v.idx(c.mx, c.my).unwrap();
            if v.solid(idx) {
                return (c, idx);
            }
        }
    }

    #[test]
    fn rays_hit_walls_doors_at_the_right_distance() {
        let map = test_map();
        // From the centre of (5, 5) looking north: door at (5, 2), its face 2.5 tiles away.
        let v = view(&map, (5.5, 5.5), Direction::North);
        let (hit, idx) = first_wall(&v, v.dir);
        assert!((hit.dist - 2.5).abs() < 1e-4, "{}", hit.dist);
        assert!(v.door(idx) && hit.side == 1);
        assert_eq!(hit.edge, ((5, 3), (6, 3)));
        // Looking south: pillar at (5, 7), face 1.5 away.
        let v = view(&map, (5.5, 5.5), Direction::South);
        assert!((first_wall(&v, v.dir).0.dist - 1.5).abs() < 1e-4);
        // Looking east: outer wall at x = 9, face 3.5 away, not a door.
        let v = view(&map, (5.5, 5.5), Direction::East);
        let (hit, idx) = first_wall(&v, v.dir);
        assert!((hit.dist - 3.5).abs() < 1e-4 && !v.door(idx) && hit.side == 0);
        assert_eq!(hit.edge, ((9, 5), (9, 6)));
    }

    /// The test room with every tile at floor 0, ceiling 1.
    fn flat(map: &Map, pos: (f32, f32), facing: Direction) -> View<'_> {
        let mut v = view(map, pos, facing);
        v.cells.iter_mut().for_each(|c| *c = Cell { floor: 0.0, ceil: 1.0 });
        v.eye = EYE;
        v
    }

    #[test]
    fn a_step_up_draws_its_riser_and_raises_the_floor_beyond() {
        let map = test_map();
        let mut v = flat(&map, (5.5, 5.5), Direction::North);
        let (step, beyond) = (map.xy_idx(5, 4), map.xy_idx(5, 3));
        v.cells[step].floor = 0.25;
        v.cells[beyond].floor = 0.25;
        let mut fb = Framebuffer::new(384, 352);
        let depth = draw_world(&v, &mut fb);
        let f = Frame::new(&v, &fb);
        // The riser is 0.5 ahead (the boundary between rows 5 and 4), from height 0 to 0.25.
        let (y_top, y_bottom) = (f.y_of(&v, 0.25, 0.5), f.y_of(&v, 0.0, 0.5));
        let mid = ((y_top + y_bottom.min(352.0)) / 2.0) as usize;
        assert!((depth[mid * 384 + 192] - 0.5).abs() < 1e-3, "{}", depth[mid * 384 + 192]);
        // Just above the riser's top: the raised floor, starting right behind it.
        let above = (y_top - 2.0) as usize;
        assert!(depth[above * 384 + 192] > 0.5 && depth[above * 384 + 192] < 0.6, "{}", depth[above * 384 + 192]);
        // Without the step, the riser's rows would show flat floor further away.
        let flat_v = flat(&map, (5.5, 5.5), Direction::North);
        let flat_depth = draw_world(&flat_v, &mut fb);
        assert!(flat_depth[mid * 384 + 192] > 0.55);
    }

    #[test]
    fn a_lower_ceiling_draws_the_wall_above_it() {
        let map = test_map();
        let mut v = flat(&map, (5.5, 5.5), Direction::North);
        for y in 1..5 {
            v.cells[map.xy_idx(5, y)].ceil = 0.75;
        }
        let mut fb = Framebuffer::new(384, 352);
        let depth = draw_world(&v, &mut fb);
        let f = Frame::new(&v, &fb);
        // Between ceiling heights 1 and 0.75 at the boundary 0.5 ahead: a wall at depth 0.5.
        let mid = ((f.y_of(&v, 1.0, 0.5) + f.y_of(&v, 0.75, 0.5)) / 2.0) as usize;
        assert!((depth[mid * 384 + 192] - 0.5).abs() < 1e-3);
        assert_ne!(fb.pixels[mid * 384 + 192], 0);
    }

    #[test]
    fn blocks_under_the_sky_show_sky_above_them() {
        // Forest: an open field with one tree (a block) north of the camera.
        let mut map = Map::new(2, 12, 12, "field");
        for i in 0..map.tiles.len() {
            map.tiles[i] = TileType::Grass;
            map.revealed_tiles[i] = true;
            map.visible_tiles[i] = true;
        }
        let tree = map.xy_idx(6, 1);
        map.tiles[tree] = TileType::Wall;
        let mut v = View::new(&map, Theme::Forest, (6.5, 9.5), Direction::North.angle(), 0.0);
        v.cells.iter_mut().for_each(|c| c.floor = 0.0);
        v.cells[tree].floor = 1.75;
        v.eye = EYE;
        let mut fb = Framebuffer::new(384, 352);
        let depth = draw_world(&v, &mut fb);
        let f = Frame::new(&v, &fb);
        // The tree's face is 7.5 ahead and stands from 0 to 1.75: above that, sky.
        let face = f.y_of(&v, 1.0, 7.5) as usize;
        assert!((depth[face * 384 + 192] - 7.5).abs() < 1e-3);
        let sky = (f.y_of(&v, 1.75, 7.5) - 3.0) as usize;
        assert_eq!(depth[sky * 384 + 192], f32::MAX);
        assert_ne!(fb.pixels[sky * 384 + 192], 0);
    }

    #[test]
    fn sprites_project_to_where_their_ray_points() {
        let map = test_map();
        for facing in Direction::ALL {
            let v = view(&map, (5.5, 5.5), facing);
            // Straight ahead: centre of the screen, at its distance.
            let (depth, x) = project(&v, (5.5 + v.dir.0 * 3.0, 5.5 + v.dir.1 * 3.0), 384.0).unwrap();
            assert!((depth - 3.0).abs() < 1e-3 && (x - 192.0).abs() < 1e-2, "{facing:?}: {depth} {x}");
            // Along the right edge ray (dir + plane): the right edge of the screen.
            let (_, x) = project(&v, (5.5 + (v.dir.0 + v.plane.0) * 2.0, 5.5 + (v.dir.1 + v.plane.1) * 2.0), 384.0).unwrap();
            assert!((x - 384.0).abs() < 1e-2, "{facing:?}: right edge at {x}");
            // Halfway to the left edge: a quarter of the way across.
            let (_, x) = project(&v, (5.5 + (v.dir.0 - v.plane.0 * 0.5) * 2.0, 5.5 + (v.dir.1 - v.plane.1 * 0.5) * 2.0), 384.0).unwrap();
            assert!((x - 96.0).abs() < 1e-2, "{facing:?}: {x}");
            // Behind the camera: not drawn.
            assert!(project(&v, (5.5 - v.dir.0 * 2.0, 5.5 - v.dir.1 * 2.0), 384.0).is_none());
        }
    }

    #[test]
    fn plane_points_right_of_facing() {
        // Facing north, the right edge of the screen looks north-east.
        let map = test_map();
        let v = view(&map, (5.5, 5.5), Direction::North);
        let right = (v.dir.0 + v.plane.0, v.dir.1 + v.plane.1);
        assert!(right.0 > 0.0 && right.1 < 0.0);
    }

    #[test]
    fn corners_blend_light_and_darken_beside_walls() {
        let mut map = test_map();
        map.outdoors = false;
        // A bright tile at (3, 5), everything else dim.
        for i in 0..100 {
            map.light[i] = RGB::from_f32(0.2, 0.2, 0.2);
        }
        let bright = map.xy_idx(3, 5);
        map.light[bright] = RGB::from_f32(1.0, 1.0, 1.0);
        let v = view(&map, (5.5, 5.5), Direction::North);
        let c = &v.corners;
        // Corner (3, 5) touches the bright tile and three dim ones: average 0.4.
        assert_eq!(c.light[c.at(3, 5)][0], (0.4f32 * 256.0) as u32);
        // Light fades smoothly across the bright tile: brighter in its middle than at its edge.
        let mid = c.floor_light(3, 5, 128, 128)[0];
        let edge = c.floor_light(4, 5, 128, 128)[0];
        assert!(mid > edge, "{mid} vs {edge}");
        // Open corner: no occlusion. Corner by the west wall (2 of 4 tiles wall): darker.
        // Room corner (3 of 4 wall): darker still.
        let (open, by_wall, in_corner) = (c.occlusion[c.at(4, 4)], c.occlusion[c.at(1, 4)], c.occlusion[c.at(1, 1)]);
        assert_eq!(open, 256);
        assert!(by_wall < open && in_corner < by_wall, "{open} {by_wall} {in_corner}");
    }
 
    #[test]
    fn fog_replaces_black_at_distance() {
        let fog = Theme::Cavern.fog();
        assert_eq!(fog_q(0xFFFFFF, fog, 256), 0xFFFFFF, "no fade: unchanged");
        assert_eq!(fog_q(0xFFFFFF, fog, 0), fog, "fully faded: fog colour");
        assert_eq!(fade_at(0.0, Theme::Dungeon), 256);
        assert_eq!(fade_at(100.0, Theme::Dungeon), 0);
    }

    #[test]
    fn floating_text_stays_on_screen() {
        let (w, h) = (384.0, 352.0);
        let (proj, horizon) = ((w / 2.0) / PLANE, h / 2.0);
        // Adjacent target (the usual melee case), far target, and one at the edge of view.
        for (d, x) in [(1.0, 192.0), (0.6, 192.0), (6.0, 192.0), (1.0, 5.0), (1.0, 380.0)] {
            for step in 0..=10 {
                let progress = step as f32 / 10.0;
                let head = horizon + proj * (EYE - 0.85) / d;
                let (size, cx, top) = text_layout(d, x, progress, 4, proj, head, w);
                let half = 4.0 * size * 0.8 / 2.0;
                assert!(size <= TEXT_MAX_PX);
                assert!(top >= TEXT_TOP_MARGIN - 1e-3, "d {d} p {progress}: top {top}");
                assert!(top + size <= h && cx - half >= 0.0 && cx + half <= w, "d {d} x {x}: {cx}");
            }
        }
        // Text still rises: the end is higher than the start.
        let head = horizon + proj * (EYE - 0.85);
        let (_, _, start) = text_layout(1.0, 192.0, 0.0, 4, proj, head, w);
        let (_, _, end) = text_layout(1.0, 192.0, 1.0, 4, proj, head, w);
        assert!(end < start);
    }

    #[test]
    fn sprites_show_under_a_ceiling() {
        // Indoors the top screen row is ceiling right above the camera: a sprite further
        // away must still be drawn wherever nothing nearer covers it.
        let map = test_map();
        let v = flat(&map, (5.5, 5.5), Direction::North);
        let mut fb = Framebuffer::new(384, 352);
        let zbuf = draw_world(&v, &mut fb);
        let before = fb.clone();
        let font = crate::engine::font::Font::from_png(include_bytes!("../../resources/terminal8x8.png"), 8, 8).unwrap();
        let world = (5.5, 3.5);
        let (depth, screen_x) = project(&v, world, 384.0).unwrap();
        let sprite = Billboard {
            depth,
            screen_x,
            world,
            floor: v.floor_at(world),
            kind: BillboardKind::Sprite { glyph: 219, color: RGB::from_f32(1.0, 0.0, 0.0), item: false, flash: 0.0, bob: 0.0 },
        };
        draw_billboards(&v, &mut fb, &font, &zbuf, std::slice::from_ref(&sprite));
        let changed = fb.pixels.iter().zip(&before.pixels).filter(|(a, b)| a != b).count();
        assert!(changed > 500, "only {changed} sprite pixels drawn");
    }

    #[test]
    fn light_falls_off_above_the_standard_ceiling_height() {
        assert_eq!(height_falloff(0.0), 256);
        assert_eq!(height_falloff(1.0), 256, "standard rooms look as they did");
        assert!(height_falloff(1.5) < 256 && height_falloff(2.5) < height_falloff(1.5));
    }

    #[test]
    fn renders_a_frame_with_walls_floor_and_ceiling() {
        let map = test_map();
        let v = view(&map, (5.5, 5.5), Direction::North);
        let mut fb = Framebuffer::new(384, 352);
        let zbuf = draw_world(&v, &mut fb);
        assert!(zbuf.iter().all(|&d| d < 10.0), "every pixel is floor, ceiling or wall in a closed room");
        let lit = fb.pixels.iter().filter(|&&p| p != 0).count();
        assert!(lit > fb.pixels.len() * 9 / 10, "only {lit} lit pixels");
        // At eye level the centre column hits the door 2.5 tiles away.
        let d = zbuf[176 * 384 + 192];
        assert!((d - 2.5).abs() < 0.05, "{d}");
    }

     #[test]
    fn shadows_darken_the_floor_under_a_sprite() {
        let map = test_map();
        let v = view(&map, (5.5, 5.5), Direction::North);
        let mut fb = Framebuffer::new(384, 352);
        let zbuf = draw_world(&v, &mut fb);
        let before = fb.clone();
        let (depth, screen_x) = project(&v, (5.5, 3.5), 384.0).unwrap();
        let floor = v.floor_at((5.5, 3.5));
        let sprite = Billboard {
            depth,
            screen_x,
            world: (5.5, 3.5),
            floor,
            kind: BillboardKind::Sprite { glyph: 64, color: RGB::from_f32(1.0, 1.0, 0.0), item: false, flash: 0.0, bob: 0.0 },
        };
        draw_shadows(&v, &mut fb, &zbuf, std::slice::from_ref(&sprite));
        // At the sprite's feet (2 tiles ahead, centre column) the floor got darker.
        let y = (176.0 + projection(&fb) * (v.eye - floor) / depth) as i32;
        let lum = |p: u32| (p >> 16 & 0xFF) + (p >> 8 & 0xFF) + (p & 0xFF);
        assert!(lum(fb.get(192, y)) < lum(before.get(192, y)));
        // Far from it, nothing changed.
        assert_eq!(fb.get(20, 340), before.get(20, 340));
    }
 
    /// Renders a fixed cavern scene with every billboard kind to `target/fp_snapshot.png`, for
    /// eyeballing the look: `cargo test --release fp_snapshot -- --ignored`
    #[test]
    #[ignore]
    fn fp_snapshot() {
        // A 16x12 cave with two wall pillars: coloured torches far left (warm) and right (cold), and one near the camera.
        let mut map = Map::new(3, 16, 12, "snapshot");
        map.outdoors = false;
        for y in 1..11 {
            for x in 1..15 {
                let idx = map.xy_idx(x, y);
                map.tiles[idx] = TileType::Floor;
            }
        }
        for (x, y) in [(5, 4), (10, 4), (5, 3), (10, 3)] {
            let idx = map.xy_idx(x, y);
            map.tiles[idx] = TileType::Wall;
        }
        let water = map.xy_idx(8, 3);
        map.tiles[water] = TileType::ShallowWater;
        for i in 0..map.tiles.len() {
            map.revealed_tiles[i] = true;
            map.visible_tiles[i] = true;
            let (px, py) = ((i % 16) as f32, (i / 16) as f32);
            let torch = |tx: f32, ty: f32, c: [f32; 3]| {
                let d = ((px - tx).powi(2) + (py - ty).powi(2)).sqrt();
                let k = (1.0 - d / 5.0).max(0.0);
                [c[0] * k, c[1] * k, c[2] * k]
            };
            let (a, b, c) = (torch(3.0, 2.0, [1.0, 0.7, 0.35]), torch(13.0, 2.0, [0.35, 0.55, 1.0]), torch(7.0, 7.0, [1.0, 0.8, 0.5]));
            map.light[i] = RGB::from_f32(0.05 + a[0] + b[0] + c[0], 0.05 + a[1] + b[1] + c[1], 0.07 + a[2] + b[2] + c[2]);
        }
        let v = View::new(&map, Theme::Cavern, (8.0, 9.5), Direction::North.angle(), 0.0);
        let mut fb = Framebuffer::new(384, 352);
        let zbuf = draw_world(&v, &mut fb);
        let font = crate::engine::font::Font::from_png(include_bytes!("../../resources/terminal8x8.png"), 8, 8).unwrap();
        let glyph = crate::engine::to_cp437;
        let mut billboards: Vec<Billboard> = [
            ((7.5, 6.5), BillboardKind::Sprite { glyph: glyph('k'), color: RGB::from_f32(1.0, 0.3, 0.3), item: false, flash: 0.0, bob: 0.0 }),
            ((8.9, 7.8), BillboardKind::Sprite { glyph: glyph('!'), color: RGB::from_f32(1.0, 0.0, 1.0), item: true, flash: 0.0, bob: 0.0 }),
            ((8.2, 6.6), BillboardKind::Particle { glyph: glyph('*'), fg: RGB::from_f32(1.0, 0.8, 0.2), glow: RGB::from_f32(1.0, 0.4, 0.0), alpha: 1.0 }),
            ((10.5, 5.5), BillboardKind::Ghost { glyph: glyph('g'), fg: RGB::from_f32(0.4, 1.0, 0.4), progress: 0.4 }),
            ((7.5, 6.5), BillboardKind::Text { text: "-7".to_string(), color: RGB::from_f32(1.0, 0.2, 0.2), progress: 0.3 }),
        ]
        .into_iter()
        .filter_map(|(world, kind)| project(&v, world, 384.0).map(|(depth, screen_x)| Billboard { depth, screen_x, world, floor: v.floor_at(world), kind }))
        .collect();
        billboards.sort_by(|a, b| b.depth.total_cmp(&a.depth));
        draw_shadows(&v, &mut fb, &zbuf, &billboards);
        draw_billboards(&v, &mut fb, &font, &zbuf, &billboards);
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/target/fp_snapshot.png");
        std::fs::write(path, fb.to_png()).unwrap();
        println!("wrote {path}");
    }

    /// `cargo test --release fp_frame_cost -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn fp_frame_cost() {
        // A big open lit room: worst case for floor casting (every pixel is floor or ceiling).
        let mut map = Map::new(4, 80, 50, "bench");
        for y in 1..49 {
            for x in 1..79 {
                let idx = map.xy_idx(x, y);
                map.tiles[idx] = if (x + y) % 7 == 0 { TileType::Road } else { TileType::Floor };
            }
        }
        map.outdoors = false;
        for i in 0..map.tiles.len() {
            map.revealed_tiles[i] = true;
            map.visible_tiles[i] = true;
            map.light[i] = RGB::from_f32(0.9, 0.8, 0.6);
        }
        let mut fb = Framebuffer::new(384, 352);
        for (name, facing) in [("along the room", Direction::East), ("diagonal", Direction::SouthEast)] {
            let start = std::time::Instant::now();
            for _ in 0..200 {
                let v = view(&map, (10.5, 25.5), facing);
                draw_world(&v, &mut fb);
            }
            println!("first-person frame ({name}): {:.2} ms", start.elapsed().as_secs_f64() * 1000.0 / 200.0);
        }
    }

    #[test]
    fn unexplored_tiles_are_black() {
        let mut map = test_map();
        map.revealed_tiles.iter_mut().for_each(|r| *r = false);
        map.visible_tiles.iter_mut().for_each(|r| *r = false);
        let v = view(&map, (5.5, 5.5), Direction::North);
        let mut fb = Framebuffer::new(64, 64);
        draw_world(&v, &mut fb);
        assert!(fb.pixels.iter().all(|&p| p == 0));
    }
}