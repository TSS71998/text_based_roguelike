use super::textures::{self, Texture, Textures, SIZE};
use super::{UI_LAYER, VIEW3D_LAYER, VIEWPORT};
use crate::engine::{font::Font, framebuffer::Framebuffer, Ctx, Direction, Point, RGB, RGBA};
use crate::presentation::Presentation;
use crate::{tile_def, Door, Facing, Hidden, Map, Position, Renderable, TileShape, TileType};
use specs::prelude::*;
use std::f32::consts::{PI, TAU};

const PLANE: f32 = 0.66;
const MAX_STEPS: usize = 64;
const TURN_RATE: f32 = 14.0;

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

#[derive(Clone, Copy)]
enum Lit {
    Unknown,
    Remembered,
    Seen([f32; 3])
}

const REMEMBERED: f32 = 0.28;

#[derive(Clone, Copy)]
struct TileShade {
    floor: &'static Texture,
    ceil: Option<&'static Texture>,
    lit: Lit,
    light: [u32; 3],
    water: bool,
    deep: bool
}

#[inline]
fn shade_q(c: u32, m: [u32; 3]) -> u32 {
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
fn light_q(c: u32, t: &TileShade, fade: u32) -> u32 {
    match t.lit {
        Lit::Unknown => 0,
        Lit::Remembered => grey_q(c, (REMEMBERED * fade as f32) as u32),
        Lit::Seen(_) => shade_q(c, [(t.light[0] * fade) >> 8, (t.light[1] * fade) >> 8, (t.light[2] * fade) >> 8])
    }
}

fn fade_at(dist: f32, theme: Theme) -> f32 {
    let t = (1.0 - dist / theme.fade_distance()).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t) * 0.85 + 0.15 * t
}

struct View<'a> {
    map: &'a Map,
    lit: Vec<Lit>,
    shades: Vec<TileShade>,
    theme: Theme,
    tex: &'static Textures,
    pos: (f32, f32),
    dir: (f32, f32),
    plane: (f32, f32),
    angle: f32,
    time: f32
}

impl <'a> View<'a> {
    fn new(map: &'a Map, theme: Theme, pos: (f32, f32), angle: f32, time: f32) -> View<'a> {
        let mut v = View {
            map,
            lit: tile_lighting(map),
            shades: Vec::new(),
            theme,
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
                let lit = v.lit[i];
                let light = match lit {
                    Lit::Seen(l) => [(l[0] * 256.0) as u32, (l[1] * 256.0) as u32, (l[2] * 256.0) as u32],
                    _ => [0; 3]
                };
                TileShade {
                    floor: v.floor_texture(tile),
                    ceil: v.ceiling_texture(tile),
                    lit,
                    light,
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
        draw_sprites(&view, ecs, presentation.as_deref(), player, fb, font, &zbuf);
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
    let sky = v.theme.has_sky().then(|| sky_column(v, w));
    let flow = ((v.time * 6.0) as usize, (v.time * 3.0) as usize);

    for y in horizon..h {
        let p = (y - horizon) as f32 + 0.5;
        let dist = proj * 0.5 / p;
        let fade = fade_at(dist, v.theme);
        let (step_x, step_y) = (dist * (right.0 - left.0) / w as f32, dist * (right.1 - left.1) / w as f32);
        let (mut fx, mut fy) = (v.pos.0 + dist * left.0 + step_x * 0.5, v.pos.1 + dist * left.1 + step_y * 0.5);
        let ceil_y = h - 1 - y;
        let sky_row = sky.as_ref().map(|s| sky_gradient(ceil_y, horizon, s));

        let (fade_q, ceil_fade_q) = ((fade * 256.0) as u32, (fade * 0.8 * 256.0) as u32);
        let sky_px = |x: usize| sky.as_ref().map_or(0, |s| sky_pixel(s, sky_row.unwrap(), x, ceil_y));
        let (mw, mh) = (v.map.width, v.map.height);
        for x in 0..w {
            let (tx, ty) = (fx.floor() as i32, fy.floor() as i32);
            let (floor_px, ceil_px) = if tx >= 0 && ty >= 0 && tx < mw && ty < mh {
                let t = &v.shades[(ty * mw + tx) as usize];
                let (u, tv) = (((fx - tx as f32) * SIZE as f32) as usize, ((fy - ty as f32) * SIZE as f32) as usize);
                let mut floor = if t.water {
                    light_q(t.floor.at(u + flow.0, tv + flow.1), t, fade_q)
                } else {
                    light_q(t.floor.at(u, tv), t, fade_q)
                };
                if t.deep {
                    floor = shade_q(floor, [154, 154, 192]);
                }
                let ceil = match t.ceil {
                    Some(tex) => light_q(tex.at(u, tv), t, ceil_fade_q),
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

fn sky_column(v: &View, w: usize) -> Vec<f32> {
    (0..w).map(|x| v.angle + ((2.0 * x as f32 / w as f32 - 1.0) * PLANE).atan()).collect()
}

fn sky_gradient(y: usize, horizon: usize, _cols: &[f32]) -> u32 {
    let t = y as f32 / horizon as f32;
    let c = RGB::from_f32(0.01, 0.02, 0.08).lerp(RGB::from_f32(0.10, 0.13, 0.28), t * t);
    crate::engine::framebuffer::pack(c)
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
        let fade = fade_at(hit.dist, v.theme) * if hit.side == 1 { 0.78 } else { 1.0 };
        let shade = TileShade {
            floor: tex,
            ceil: None,
            lit: hit.lit,
            light: match hit.lit {
                Lit::Seen(l) => [(l[0] * 256.0) as  u32, (l[1] * 256.0) as  u32, (l[2] * 256.0) as  u32],
                _ => [0; 3]
            },
            water: false,
            deep: false
        };
        let fade_q = (fade * 256.0) as u32;
        let tex_step = SIZE as f32 / line;
        let mut tv = (y0 as f32 + 0.5 - top) * tex_step;
        for y in y0..y1 {
            fb.pixels[y * w + x] = light_q(tex.at(u, tv as usize), &shade, fade_q);
            tv += tex_step;
        }
    }
    zbuf
}

struct Hit {
    dist: f32,
    side: u8,
    along: f32,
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
        if (side == 0 && ray.0 < 0.0) || (side == 1 && ray.1 > 0.0) {
            along = 1.0 - along;
        }

        let front = if side == 0 { v.idx(mx - sx, my) } else { v.idx(mx, my - sy)};
        let lit = match v.lit[idx] {
            Lit::Unknown => Lit::Unknown,
            own => front.map_or(own, |f| match (own, v.lit[f]) {
                (Lit::Seen(_), Lit::Seen(l)) => Lit::Seen(l),
                (own, _) => own
            })
        };
        let shape = tile_def(v.map.tiles[idx]).shape;
        return Some(Hit {
            dist,
            side,
            along,
            door: !tile_def(v.map.tiles[idx]).opaque,
            column: shape == TileShape::Column,
            lit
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

/// Creatures and items as billboards of their glyphs, standing on the floor.
fn draw_sprites(v: &View, ecs: &World, presentation: Option<&Presentation>, player: Entity, fb: &mut Framebuffer, font: &Font, zbuf: &[f32]) {
    let (w, h) = (fb.width as i32, fb.height as i32);
    let proj = projection(fb);
    let horizon = h as f32 / 2.0;
    let entities = ecs.entities();
    let positions = ecs.read_storage::<Position>();
    let renderables = ecs.read_storage::<Renderable>();
    let hidden = ecs.read_storage::<Hidden>();
    let doors = ecs.read_storage::<Door>();

    let mut sprites: Vec<(f32, f32, Entity, &Renderable, usize)> = Vec::new();
    for (e, pos, r, _, _) in (&entities, &positions, &renderables, !&hidden, !&doors).join() {
        if e == player {
            continue;
        }
        let Some(idx) = v.idx(pos.x, pos.y) else { continue };
        if !v.map.visible_tiles.get(idx).copied().unwrap_or(false) {
            continue;
        }
        let (sx, sy) = presentation.and_then(|p| p.visual_pos(e)).unwrap_or((pos.x as f32, pos.y as f32));
        let Some((depth, screen_x)) = project(v, (sx + 0.5, sy + 0.5), w as f32) else { continue };
        sprites.push((depth, screen_x, e, r, idx));
    }
    sprites.sort_by(|a, b| b.0.total_cmp(&a.0));

    let (gw, gh) = (font.glyph_w, font.glyph_h);
    for (depth, screen_x, e, r, idx) in sprites {
        let scale = if r.render_order >= 2 { 0.38 } else { 0.72 };
        let size = proj * scale / depth;
        let floor_y = horizon + proj * 0.5 / depth;
        let (top, left) = (floor_y - size, screen_x - size / 2.0);
        let (x0, x1) = ((left.max(0.0)) as i32, ((left + size).ceil() as i32).min(w));
        let (y0, y1) = ((top.max(0.0)) as i32, (floor_y.ceil() as i32).min(h));
        if x0 >= x1 || y0 >= y1 {
            continue;
        }
        let fade= fade_at(depth, v.theme);
        let lit = match v.lit[idx] {
            Lit::Seen(l) => [l[0].max(0.35) * fade, l[1].max(0.35) * fade, l[2].max(0.35) * fade],
            _ => [0.3 * fade; 3]
        };
        let flash = presentation.map_or(0.0, |p| p.flash(e));
        let base = RGB::from_f32(r.fg.r * lit[0], r.fg.g * lit[1], r.fg.b * lit[2]);
        let color = crate::engine::framebuffer::pack(base.lerp(RGB::from_f32(1.0, 1.0, 1.0), flash));
        let mask = font.glyph_mask(r.glyph);
        for x in x0..x1 {
            if depth >= zbuf[x as usize] {
                continue;
            }
            let gx = (((x as f32 + 0.5 - left) / size) * gw as f32) as usize;
            if gx >= gw {
                continue;
            }
            for y in y0..y1 {
                let gy = (((y as f32 + 0.5 - top) / size) * gh as f32) as usize;
                if gy < gh && mask[gy * gw + gx] {
                    fb.pixels[(y * w + x) as usize] = color;
                }
            }
        }
    }
}

fn draw_overlay(ctx: &mut Ctx, facing: Direction) {
    ctx.set_active_console(UI_LAYER);
    let (vx, vy, vw, vh) = VIEWPORT;
    let bg = RGBA::from_f32(0.0, 0.0, 0.0, 0.55);
    let heading = format!(" {}", facing.name());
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
        // Looking south: pillar at (5, 7), face 1.5 away.
        let v = view(&map, (5.5, 5.5), Direction::South);
        assert!((cast(&v, v.dir).unwrap().dist - 1.5).abs() < 1e-4);
        // Looking east: outer wall at x = 9, face 3.5 away, not a door.
        let v = view(&map, (5.5, 5.5), Direction::East);
        let hit = cast(&v, v.dir).unwrap();
        assert!((hit.dist - 3.5).abs() < 1e-4 && !hit.door && hit.side == 0);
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