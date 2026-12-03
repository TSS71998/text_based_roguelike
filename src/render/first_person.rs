use super::textures::{self, Texture, Textures, SIZE};
use super::{UI_LAYER, VIEW3D_LAYER, VIEWPORT};
use crate::engine::framebuffer::{blend, pack};
use crate::engine::{font::Font, framebuffer::Framebuffer, Ctx, Direction, Point, RGB, RGBA};
use crate::presentation::{EffectKind, Presentation};
use crate::{tile_def, Door, Facing, Hidden, Map, ParticleLifetime, Position, Renderable, TileShape, TileType};
use specs::prelude::*;
use std::f32::consts::{PI, TAU};

const PLANE: f32 = 0.66;
const MAX_STEPS: usize = 64;
const TURN_RATE: f32 = 14.0;
const OCCLUSION: f32 = 0.6;
const REMEMBERED: f32 = 0.28;
const SPRITE_MIN_LIGHT: f32 = 0.3;

type Q3 = [u32; 3];

#[derive(Default)]
pub struct Camera {
    angle: f32,
    valid: bool,
    time: f32
}

impl Camera  {
    pub fn invalidate(&mut self) {
        self.valid = false;
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Theme {
    Town,
    Forest,
    Cavern,
    Dungeon
}

impl Theme {
    fn for_depth(depth: i32) -> Theme {
        match depth {
            1 => Theme::Town,
            2 => Theme::Forest,
            3 => Theme::Cavern,
            _ => Theme::Dungeon
        }
    }

    fn has_sky(self) -> bool {
        matches!(self, Theme::Town | Theme::Forest)
    }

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

    #[inline]
    fn floor_light(&self, tx: i32, ty: i32, wu: u32, wv: u32) ->  Q3 {
        let c = self.at(tx, ty);
        let (a, b, d, e) = (self.floor[c], self.floor[c + 1], self.floor[c + self.stride], self.floor[c + self.stride + 1]);
        [bilerp(a[0], b[0], d[0], e[0], wu, wv), bilerp(a[1], b[1], d[1], e[1], wu, wv), bilerp(a[2], b[2], d[2], e[2], wu, wv)]
    }

    #[inline]
    fn floor_occlusion(&self, tx: i32, ty: i32, wu: u32, wv: u32) -> u32 {
        let c = self.at(tx, ty);
        let o = &self.occlusion;
        bilerp(o[c], o[c + 1], o[c + self.stride], o[c + self.stride + 1], wu, wv)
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

fn wall_occlusion_rows(ceiling: bool) -> [u32; SIZE] {
    let mut rows = [256; SIZE];
    for (v, r) in rows.iter_mut().enumerate() {
        let t = v as f32 / (SIZE - 1) as f32;
        let near_floor = ((t - 0.72) / 0.28).clamp(0.0, 1.0);
        let near_ceiling = if ceiling { ((0.2 - t) / 0.2).clamp(0.0, 1.0) } else { 0.0 };
        *r = ((1.0 - 0.38 * near_floor * near_floor - 0.25 * near_ceiling * near_ceiling) * 256.0) as u32;
    }
    rows
}

struct View<'a> {
    map: &'a Map,
    lit: Vec<Lit>,
    shades: Vec<TileShade>,
    corners: Corners,
    theme: Theme,
    fog: u32, 
    tex: &'static Textures,
    pos: (f32, f32),
    dir: (f32, f32),
    plane: (f32, f32),
    angle: f32,
    time: f32
}

impl <'a> View<'a> {
    fn new(map: &'a Map, theme: Theme, pos: (f32, f32), angle: f32, time: f32) -> View<'a> {
        let lit = tile_lighting(map);
        let blocks = |idx: usize| tile_def(map.tiles[idx]).opaque || map.view_blocked.get(idx).copied().unwrap_or(false);
        let corners = Corners::build(map, &lit, blocks);
        let mut v = View {
            map,
            lit,
            shades: Vec::new(),
            corners,
            theme,
            fog: theme.fog(),
            tex: textures::get(),
            pos,
            dir: (angle.cos(), angle.sin()),
            plane: (-angle.sin() * PLANE, angle.cos() * PLANE),
            angle,
            time,
        };
        v.shades = (0..map.tiles.len())
            .map(|i| {
                let tile = map.tiles[i];
                TileShade {
                    floor: v.floor_texture(tile),
                    ceil: v.ceiling_texture(tile),
                    lit: v.lit[i],
                    water: matches!(tile, TileType::ShallowWater | TileType::DeepWater),
                    deep: tile == TileType::DeepWater
                }
            })
            .collect();
        v
    }

    fn idx(&self, x: i32, y: i32) -> Option<usize> {
        (x >= 0 && y >= 0 && x < self.map.width && y < self.map.height).then(|| self.map.xy_idx(x, y))
    }

    fn blocks(&self, idx: usize) -> bool {
        tile_def(self.map.tiles[idx]).opaque || self.map.view_blocked.get(idx).copied().unwrap_or(false)
    }

    fn floor_texture(&self, tile: TileType) -> &'static Texture {
        let t = self.tex;
        match tile {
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

    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn surface(&self, texel: u32, t: &TileShade, tx: i32, ty: i32, wu: u32, wv: u32, fade: u32) -> u32 {
        match t.lit {
            Lit::Unknown => 0,
            Lit::Remembered => {
                let o = self.corners.floor_occlusion(tx, ty, wu, wv);
                fog_q(grey_q(texel, (REMEMBERED * o as f32) as u32), self.fog, fade)
            }
            Lit::Seen(_) => fog_q(shade_q(texel, self.corners.floor_light(tx, ty, wu, wv)), self.fog, fade),
        }
    }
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

    let (angle, time) = {
        let mut cam = ecs.try_fetch_mut::<Camera>();
        let target = facing.angle();
        match cam.as_deref_mut() {
            Some(c) => {
                if !c.valid {
                    c.angle = target;
                    c.valid = true;
                }
                let diff = (target - c.angle + PI).rem_euclid(TAU) - PI;
                c.angle += diff * (1.0 - (-TURN_RATE * dt).exp());
                if (target - c.angle).abs() < 1e-3 {
                    c.angle = target;
                }
                c.time += dt;
                (c.angle, c.time)
            }
            None => (target, 0.0)
        }
    };

    let map = ecs.fetch::<Map>();
    let view = View::new(&map, Theme::for_depth(map.depth), (visual.0 + 0.5, visual.1 + 0.5), angle, time);

    if let Some((fb, font)) = ctx.pixels_and_font(VIEW3D_LAYER) {
        draw_floor_and_ceiling(&view, fb);
        let zbuf = draw_walls(&view, fb);
        let billboards = collect_billboards(&view, ecs, presentation.as_deref(), player, fb.width as f32);
        draw_shadows(fb, &zbuf, &billboards);
        draw_billboards(&view, fb, font, &zbuf, &billboards);
    }
    drop(presentation);
    ctx.set_layer_visible(VIEW3D_LAYER, true);
    draw_overlay(ctx, facing);
}

fn projection(fb: &Framebuffer) -> f32 {
    (fb.width as f32 / 2.0) / PLANE
}

fn draw_floor_and_ceiling(v: &View, fb: &mut Framebuffer) {
    let (w, h) = (fb.width, fb.height);
    let horizon = h / 2;
    let proj = projection(fb);
    let (left, right) = ((v.dir.0 - v.plane.0, v.dir.1 - v.plane.1), (v.dir.0 + v.plane.0, v.dir.1 + v.plane.1));
    let sky = v.theme.has_sky().then(|| sky_columns(v, w));
    let flow = ((v.time * 6.0) as usize, (v.time * 3.0) as usize);
    let (mw, mh) = (v.map.width, v.map.height);

    for y in horizon..h {
        let p = (y - horizon) as f32 + 0.5;
        let dist = proj * 0.5 / p;
        let fade = fade_at(dist, v.theme);
        let ceil_fade = fade * 4 / 5;
        let (step_x, step_y) = (dist * (right.0 - left.0) / w as f32, dist * (right.1 - left.1) / w as f32);
        let (mut fx, mut fy) = (v.pos.0 + dist * left.0 + step_x * 0.5, v.pos.1 + dist * left.1 + step_y * 0.5);
        let ceil_y = h - 1 - y;
        let sky_row = sky_gradient(ceil_y, horizon);
        let sky_px = |x: usize| sky.as_ref().map_or(0, |s| sky_pixel(s, sky_row, x, ceil_y));

        for x in 0..w {
            let (tx, ty) = (fx.floor() as i32, fy.floor() as i32);
            let (floor_px, ceil_px) = if tx >= 0 && ty >= 0 && tx < mw && ty < mh {
                let t = &v.shades[(ty * mw + tx) as usize];
                let (fu, fv) = (fx - tx as f32, fy - ty as f32);
                let (u, tv) = ((fu * SIZE as f32) as usize, (fv * SIZE as f32) as usize);
                let (wu, wv) = ((fu * 256.0) as u32, (fv * 256.0) as u32);
                let texel = if t.water { t.floor.at(u + flow.0, tv + flow.1) } else { t.floor.at(u, tv) };
                let mut floor = v.surface(texel, t, tx, ty, wu, wv, fade);
                if t.deep {
                    floor = shade_q(floor, [154, 154, 192]);
                }
                let ceil = match t.ceil {
                    Some(tex) => v.surface(tex.at(u, tv), t, tx, ty, wu, wv, ceil_fade),
                    None => sky_px(x)
                };
                (floor, ceil)
            } else {
                (0, sky_px(x))
            };
            fb.pixels[y * w + x] = floor_px;
            fb.pixels[ceil_y * w + x] = ceil_px;
            fx += step_x;
            fy += step_y;
        }
    }
}

fn sky_columns(v: &View, w: usize) -> Vec<f32> {
    (0..w).map(|x| v.angle + ((2.0 * x as f32 / w as f32 - 1.0) * PLANE).atan()).collect()
}

fn sky_gradient(y: usize, horizon: usize) -> u32 {
    let t = y as f32 / horizon as f32;
    pack(SKY_TOP.lerp(SKY_HORIZON, t * t))
}

fn sky_pixel(cols: &[f32], base: u32, x: usize, y: usize) -> u32 {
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

fn draw_walls(v: &View, fb: &mut Framebuffer) -> Vec<f32> {
    let (w, h) = (fb.width, fb.height);
    let proj = projection(fb);
    let horizon = (h / 2) as f32;
    let mut zbuf = vec![f32::MAX; w];
    let rows = wall_occlusion_rows(!v.theme.has_sky());
    let straight = ((1.0 - OCCLUSION * 0.5) * 256.0) as u32;

    for (x, depth) in zbuf.iter_mut().enumerate() {
        let cam = 2.0 * (x as f32 + 0.5) / w as f32 - 1.0;
        let ray = (v.dir.0 + v.plane.0 * cam, v.dir.1 + v.plane.1 * cam);
        let Some(hit) = cast(v, ray) else { continue };
        *depth = hit.dist;

        let line = proj / hit.dist;
        let top = horizon - line / 2.0;
        let (y0, y1) = (top.max(0.0) as usize, ((horizon + line / 2.0).ceil() as usize).min(h));
        let tex = if hit.door { &v.tex.door } else if hit.column { &v.tex.stone } else { v.theme.wall(v.tex) };
        let u = (hit.along * SIZE as f32) as usize;
        let fade = fade_at(hit.dist, v.theme);
        let side = if hit.side == 1 { 200 } else { 256 };
 
        let (c0, c1) = hit.corners;
        let (l0, l1) = (v.corners.light[c0], v.corners.light[c1]);
        let wt = (hit.edge_t * 256.0) as u32;
        let mix = |a: u32, b: u32| (a * (256 - wt) + b * wt) >> 8;
        let occ = mix(v.corners.occlusion[c0], v.corners.occlusion[c1]);
        let corner_dark = ((occ * 256 / straight).min(256) * side) >> 8;
        let mut light = [mix(l0[0], l1[0]), mix(l0[1], l1[1]), mix(l0[2], l1[2])];
        if let (true, Lit::Seen(l)) = (light == [0; 3], hit.lit) {
            light = to_q(l);
        }
        let light = light.map(|c| (c * corner_dark) >> 8);

        let tex_step = SIZE as f32 / line;
        let mut tv = (y0 as f32 + 0.5 - top) * tex_step;
        for y in y0..y1 {
            let row = (tv as usize).min(SIZE - 1);
            let texel = tex.at(u, row);
            let k = rows[row];
            fb.pixels[y * w + x] = match hit.lit {
                Lit::Unknown => 0,
                Lit::Remembered => fog_q(grey_q(texel, (REMEMBERED * ((k * corner_dark) >> 8) as f32) as u32), v.fog, fade),
                Lit::Seen(_) => fog_q(shade_q(texel, light.map(|c| (c * k) >> 8)), v.fog, fade),
            };
            tv += tex_step;
        }
    }
    zbuf
}

struct Hit {
    dist: f32,
    side: u8,
    along: f32,
    corners: (usize, usize),
    edge_t: f32,
    door: bool,
    column: bool,
    lit: Lit
}

fn cast(v: &View, ray: (f32, f32)) -> Option<Hit> {
    let (px, py) = v.pos;
    let (mut mx, mut my) = (px.floor() as i32, py.floor() as i32);
    let (ddx, ddy) = ((1.0 / ray.0).abs(), (1.0 / ray.1).abs());
    let (sx, mut side_x) = if ray.0 < 0.0 { (-1, (px - mx as f32) * ddx) } else { (1, (mx as f32 + 1.0 - px) * ddx) };
    let (sy, mut side_y) = if ray.1 < 0.0 { (-1, (py - my as f32) * ddy) } else { (1, (my as f32 + 1.0 - py) * ddy) };

    for _ in 0..MAX_STEPS {
        let side = if side_x < side_y {
            side_x += ddx;
            mx += sx;
            0
        } else {
            side_y += ddy;
            my += sy;
            1
        };
        let idx = v.idx(mx, my)?;
        if !v.blocks(idx) {
            continue;
        }
        let dist = if side == 0 { side_x - ddx } else { side_y - ddy }.max(0.05);
        let mut along = if side == 0 { py + dist * ray.1 } else { px + dist * ray.0 };
        along -= along.floor();
        let edge_t = along;
        let corners = if side == 0 {
            let fx = if sx > 0 { mx } else { mx + 1 };
            (v.corners.at(fx, my), v.corners.at(fx, my + 1))
        } else {
            let fy = if sy > 0 { my } else { my + 1 };
            (v.corners.at(mx, fy), v.corners.at(mx + 1, fy))
        };
        if (side == 0 && ray.0 < 0.0) || (side == 1 && ray.1 > 0.0) {
            along = 1.0 - along;
        }

        let shape = tile_def(v.map.tiles[idx]).shape;
        return Some(Hit {
            dist,
            side,
            along,
            corners,
            edge_t,
            door: !tile_def(v.map.tiles[idx]).opaque,
            column: shape == TileShape::Column,
            lit: v.lit[idx]
        });
    }
    None
}

/// Where a world point appears: (distance ahead, screen x of its centre), or `None` if it is
/// behind (or almost on top of) the camera. Inverts the camera matrix `[plane dir]`.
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
        out.push(Billboard { depth, screen_x, world, kind });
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
            out.push(Billboard { depth, screen_x, world, kind });
        }
    }
    out.sort_by(|a, b| b.depth.total_cmp(&a.depth));
    out
}

fn draw_shadows(fb: &mut Framebuffer, zbuf: &[f32], billboards: &[Billboard]) {
    let (w, h) = (fb.width as i32, fb.height as i32);
    let proj = projection(fb);
    let horizon = h as f32 / 2.0;
    for b in billboards {
        let BillboardKind::Sprite { item, .. } = b.kind else { continue };
        let radius = if item { 0.18 } else { 0.3 };
        let d = b.depth;
        if d - radius < 0.25 {
            continue;
        }
        
        let (y_far, y_near) = (horizon + proj * 0.5 / (d + radius), horizon + proj * 0.5 / (d - radius));
        let y_mid = horizon + proj * 0.5 / d;
        let half_w = proj * radius / d;
        let (x0, x1) = ((b.screen_x - half_w).max(0.0) as i32, ((b.screen_x + half_w).ceil() as i32).min(w));
        let (y0, y1) = (y_far.max(0.0) as i32, (y_near.ceil() as i32).min(h));
        for y in y0..y1 {
            let fy = y as f32 + 0.5;
            let t = if fy < y_mid { (y_mid - fy) / (y_mid - y_far) } else { (fy - y_mid) / (y_near - y_mid) };
            for x in x0..x1 {
                if d >= zbuf[x as usize] {
                    continue;
                }
                let dx = (x as f32 + 0.5 - b.screen_x) / half_w;
                let e = 1.0 - (dx * dx + t * t);
                if e > 0.0 {
                    let keep = 256 - (e.min(1.0) * 0.55 * 256.0) as u32;
                    let p = &mut fb.pixels[(y * w + x) as usize];
                    *p = shade_q(*p, [keep; 3]);
                }
            }
        }
    }
}

fn draw_billboards(v: &View, fb: &mut Framebuffer, font: &Font, zbuf: &[f32], billboards: &[Billboard]) {
    let proj = projection(fb);
    let horizon = fb.height as f32 / 2.0;
    let (mw, mh) = (v.map.width, v.map.height);
    let at_height = |d: f32, height: f32| horizon + proj * (0.5 - height) / d;

    for b in billboards {
        let d = b.depth;
        let fade = fade_at(d, v.theme);
        let light = v.corners.light_at(b.world.0, b.world.1, mw, mh).map(|c| c.max((SPRITE_MIN_LIGHT * 256.0) as u32));
        match &b.kind {
            BillboardKind::Sprite { glyph, color, item, flash, bob } => {
                let size = proj * if *item { 0.38 } else { 0.72 } / d;
                let lift = if *item { 0.0 } else { (bob * 0.5 + 0.5) * 0.025 };
                // Glyphs leave their bottom pixel row empty: sink by one row so feet touch the floor.
                let bottom = at_height(d, lift) + size / font.glyph_h as f32;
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
                let centre = at_height(d, 0.45);
                let a = (*alpha * 256.0) as u32;
                glow_disc(fb, zbuf, d, b.screen_x, centre, size * 0.9, pack(*glow), a * 3 / 4);
                glyph_billboard(fb, font, zbuf, d, b.screen_x, centre - size / 2.0, size, size, *glyph, |_| (pack(*fg), a));
            }
            BillboardKind::Ghost { glyph, fg, progress } => {
                let size = proj * 0.72 / d;
                let bottom = at_height(d, progress * 0.35);
                let a = ((1.0 - progress) * 200.0) as u32;
                let c = fog_q(shade_q(pack(*fg), light), v.fog, fade);
                glyph_billboard(fb, font, zbuf, d, b.screen_x, bottom - size, size, size, *glyph, |_| (c, a));
            }
            BillboardKind::Text { text, color, progress } => {
                let size = proj * 0.24 / d;
                let n = text.chars().count() as f32;
                let bottom = at_height(d, 0.85 + progress * 0.45);
                let a = ((1.0 - progress * progress) * 256.0) as u32;
                let c = pack(*color);
                for (i, ch) in text.chars().enumerate() {
                    let cx = b.screen_x + (i as f32 - (n - 1.0) / 2.0) * size * 0.8;
                    glyph_billboard(fb, font, zbuf, d, cx, bottom - size, size, size, crate::engine::to_cp437(ch), |_| (c, a));
                }
            }
        }
    }
}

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
            if depth >= zbuf[x as usize] {
                continue;
            }
            let gx = (((x as f32 + 0.5 - left) / w) * gw as f32) as usize;
            if gx < gw && mask[gy * gw + gx] {
                let p = &mut fb.pixels[(y * fw + x) as usize];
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
            if depth >= zbuf[x as usize] {
                continue;
            }
            let (dx, dy) = ((x as f32 + 0.5 - cx) / radius, (y as f32 + 0.5 - cy) / radius);
            let e = 1.0 - (dx * dx + dy * dy);
            if e > 0.0 {
                let p = &mut fb.pixels[(y * fw + x) as usize];
                *p = add_q(*p, color, (e * e * strength as f32) as u32);
            }
        }
    }
}

fn draw_overlay(ctx: &mut Ctx, facing: Direction) {
    ctx.set_active_console(UI_LAYER);
    let (vx, vy, vw, vh) = VIEWPORT;
    let bg = RGBA::from_f32(0.0, 0.0, 0.0, 0.55);
    let heading = format!(" {} ", facing.name());
    ctx.print_color(vx + (vw - heading.len() as i32) / 2, vy, RGB::from_f32(1.0, 0.85, 0.3), bg, &heading);
    let help = " Tab map  \u{2191}\u{2193} step  \u{2190}\u{2192} turn  Q/E strafe ";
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

    #[test]
    fn rays_hit_walls_doors_at_the_right_distance() {
        let map = test_map();
        // From the centre of (5, 5) looking north: door at (5, 2), its face 2.5 tiles away.
        let v = view(&map, (5.5, 5.5), Direction::North);
        let hit = cast(&v, v.dir).unwrap();
        assert!((hit.dist - 2.5).abs() < 1e-4, "{}", hit.dist);
        assert!(hit.door && hit.side == 1);
        assert_eq!(hit.corners, (v.corners.at(5, 3), v.corners.at(6, 3)));
        // Looking south: pillar at (5, 7), face 1.5 away.
        let v = view(&map, (5.5, 5.5), Direction::South);
        assert!((cast(&v, v.dir).unwrap().dist - 1.5).abs() < 1e-4);
        // Looking east: outer wall at x = 9, face 3.5 away, not a door.
        let v = view(&map, (5.5, 5.5), Direction::East);
        let hit = cast(&v, v.dir).unwrap();
        assert!((hit.dist - 3.5).abs() < 1e-4 && !hit.door && hit.side == 0);
        assert_eq!(hit.corners, (v.corners.at(9, 5), v.corners.at(9, 6)));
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
    fn renders_a_frame_with_walls_floor_and_ceiling() {
        let map = test_map();
        let v = view(&map, (5.5, 5.5), Direction::North);
        let mut fb = Framebuffer::new(384, 352);
        draw_floor_and_ceiling(&v, &mut fb);
        let zbuf = draw_walls(&v, &mut fb);
        assert!(zbuf.iter().all(|&d| d < 10.0), "every column hits a wall in a closed room");
        let lit = fb.pixels.iter().filter(|&&p| p != 0).count();
        assert!(lit > fb.pixels.len() * 9 / 10, "only {lit} lit pixels");
        // The centre column hits the door 2.5 tiles away.
        assert!((zbuf[192] - 2.5).abs() < 0.05, "{}", zbuf[192]);
    }

     #[test]
    fn shadows_darken_the_floor_under_a_sprite() {
        let map = test_map();
        let v = view(&map, (5.5, 5.5), Direction::North);
        let mut fb = Framebuffer::new(384, 352);
        draw_floor_and_ceiling(&v, &mut fb);
        let zbuf = draw_walls(&v, &mut fb);
        let before = fb.clone();
        let (depth, screen_x) = project(&v, (5.5, 3.5), 384.0).unwrap();
        let sprite = Billboard {
            depth,
            screen_x,
            world: (5.5, 3.5),
            kind: BillboardKind::Sprite { glyph: 64, color: RGB::from_f32(1.0, 1.0, 0.0), item: false, flash: 0.0, bob: 0.0 },
        };
        draw_shadows(&mut fb, &zbuf, std::slice::from_ref(&sprite));
        // At the sprite's feet (2 tiles ahead, centre column) the floor got darker.
        let y = (176.0 + projection(&fb) * 0.5 / depth) as i32;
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
        draw_floor_and_ceiling(&v, &mut fb);
        let zbuf = draw_walls(&v, &mut fb);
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
        .filter_map(|(world, kind)| project(&v, world, 384.0).map(|(depth, screen_x)| Billboard { depth, screen_x, world, kind }))
        .collect();
        billboards.sort_by(|a, b| b.depth.total_cmp(&a.depth));
        draw_shadows(&mut fb, &zbuf, &billboards);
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
            let v = view(&map, (10.5, 25.5), facing);
            let start = std::time::Instant::now();
            for _ in 0..200 {
                draw_floor_and_ceiling(&v, &mut fb);
                draw_walls(&v, &mut fb);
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
        draw_floor_and_ceiling(&v, &mut fb);
        draw_walls(&v, &mut fb);
        assert!(fb.pixels.iter().all(|&p| p == 0));
    }
}