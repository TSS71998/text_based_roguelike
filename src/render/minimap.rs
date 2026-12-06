use crate::engine::framebuffer::{blend, pack, Framebuffer};
use crate::engine::{Direction, RGB};
use crate::map::{tile_glyph, tile_opaque};
use crate::presentation::Presentation;
use crate::{Hidden, Map, Position, Renderable};
use specs::prelude::*;

const SCALE: i32 = 3;
const RADIUS: i32 = 20;
pub const SIZE: i32 = (2 * RADIUS + 1) * SCALE;
const MARGIN: i32 = 6;

pub fn draw(ecs: &World, fb: &mut Framebuffer, facing: Direction) {
    let map = ecs.fetch::<Map>();
    let player = *ecs.fetch::<Entity>();
    let presentation = ecs.try_fetch::<Presentation>();
    let logical = *ecs.fetch::<crate::engine::Point>();
    let center = presentation.as_ref().and_then(|p| p.visual_pos(player)).unwrap_or((logical.x as f32, logical.y as f32));
    let x0 = fb.width as i32 - SIZE - MARGIN;
    let y0 = MARGIN;

    let (left, top) = (center.0 - RADIUS as f32, center.1 - RADIUS as f32);
    let screen = |wx: f32, wy: f32| (x0 + ((wx - left) * SCALE as f32).round() as i32, y0 + ((wy - top) * SCALE as f32).round() as i32);

    fill(fb, (x0 - 1, y0 - 1, SIZE + 2, SIZE + 2), 0x000000, 0.6);

    let (tx0, ty0) = (left.floor() as i32, top.floor() as i32);
    for ty in ty0..=ty0 + 2 * RADIUS + 1 {
        for tx in tx0..=tx0 + 2 * RADIUS + 1 {
            if tx < 0 || ty < 0 || tx >= map.width || ty >= map.height {
                continue;
            }
            let idx = map.xy_idx(tx, ty);
            if !map.revealed_tiles[idx] {
                continue;
            }
            let (_, fg, bg) = tile_glyph(idx, &map);
            let color = tile_color(tile_opaque(map.tiles[idx]), fg, bg);
            let (sx, sy) = screen(tx as f32, ty as f32);
            fill(fb, clip((sx, sy, SCALE, SCALE), x0, y0), color, 1.0);
        }
    }

    let positions = ecs.read_storage::<Position>();
    let renderables = ecs.read_storage::<Renderable>();
    let hidden = ecs.read_storage::<Hidden>();
    let entities = ecs.entities();
    let mut shown: Vec<(i32, (f32, f32), u32)> = Vec::new();
    for (e, pos, r, _) in (&entities, &positions, &renderables, !&hidden).join() {
        if e == player || r.render_order == 0 {
            continue;
        }
        let idx = map.xy_idx(pos.x, pos.y);
        if !map.visible_tiles.get(idx).copied().unwrap_or(false) {
            continue;
        }
        let at = presentation.as_ref().and_then(|p| p.visual_pos(e)).unwrap_or((pos.x as f32, pos.y as f32));
        shown.push((r.render_order, at, pack(r.fg)));
    }

    shown.sort_by_key(|s| std::cmp::Reverse(s.0));
    for (order, (wx, wy), color) in shown {
        let (sx, sy) = screen(wx, wy);
        let r = if order >= 2 { (sx + 1, sy + 1, 1, 1) } else { (sx, sy, SCALE, SCALE) };
        fill(fb, clip(r, x0, y0), color, 1.0);
    }

    let (px, py) = screen(center.0 + 0.5, center.1 + 0.5);
    arrow(fb, px, py, facing);

    outline(fb, (x0 - 1, y0 - 1, SIZE + 2, SIZE + 2), 0x808080);

}

fn tile_color(opaque: bool, fg: RGB, bg: RGB) -> u32 {
    let base = if bg.r + bg.g + bg.b > 0.05 { bg } else { fg };
    let k = if opaque { 0.85 } else { 0.4 };
    pack(RGB::from_f32((base.r * k).min(1.0), (base.g * k).min(1.0), (base.b * k).min(1.0)))
}

fn clip((x, y, w, h): (i32, i32, i32, i32), x0: i32, y0: i32) -> (i32, i32, i32, i32) {
    let (x1, y1) = ((x + w).min(x0 + SIZE), (y + h).min(y0 + SIZE));
    let (x, y) = (x.max(x0), y.max(y0));
    (x, y, (x1 - x).max(0), (y1 - y).max(0))
}

fn fill(fb: &mut Framebuffer, (x, y, w, h): (i32, i32, i32, i32), color: u32, alpha: f32) {
    let (fw, fh) = (fb.width as i32, fb.height as i32);
    for py in y.max(0)..(y + h).min(fh) {
        for px in x.max(0)..(x + w).min(fw) {
            let p = &mut fb.pixels[(py * fw + px) as usize];
            *p = if alpha >= 1.0 { color } else { blend(*p, color, alpha) };
        }
    }
}

fn outline(fb: &mut Framebuffer, (x, y, w, h): (i32, i32, i32, i32), color: u32) {
    fill(fb, (x, y, w, 1), color, 1.0);
    fill(fb, (x, y + h - 1, w, 1), color, 1.0);
    fill(fb, (x, y, 1, h), color, 1.0);
    fill(fb, (x + w - 1, y, 1, h), color, 1.0);
}

fn arrow(fb: &mut Framebuffer, cx: i32, cy: i32, facing: Direction) {
    let (dx, dy) = facing.delta();
    let len = ((dx * dx + dy * dy) as f32).sqrt();
    let (fx, fy) = (dx as f32 / len, dy as f32 / len);
    let (rx, ry) = (-fy, fx); // right
    let (ox, oy) = (cx as f32 + 0.5, cy as f32 + 0.5);
    let tip = (ox + fx * 5.0, oy + fy * 5.0);
    let back_l = (ox - fx * 3.0 - rx * 3.5, oy - fy * 3.0 - ry * 3.5);
    let back_r = (ox - fx * 3.0 + rx * 3.5, oy - fy * 3.0 + ry * 3.5);
    let white = 0xFF_FFFF;
    let (fw, fh) = (fb.width as i32, fb.height as i32);
    let edge = |a: (f32, f32), b: (f32, f32), p: (f32, f32)| (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
    for py in cy - 6..=cy + 6 {
        for px in cx - 6..=cx + 6 {
            if px < 0 || py < 0 || px >= fw || py >= fh {
                continue;
            }
            let p = (px as f32 + 0.5, py as f32 + 0.5);
            let (e0, e1, e2) = (edge(tip, back_r, p), edge(back_r, back_l, p), edge(back_l, tip, p));
            if (e0 >= 0.0 && e1 >= 0.0 && e2 >= 0.0) || (e0 <= 0.0 && e1 <= 0.0 && e2 <= 0.0) {
                fb.pixels[(py * fw + px) as usize] = white;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
 
    #[test]
    fn rectangles_stay_inside_the_minimap() {
        let (x0, y0) = (100, 10);
        assert_eq!(clip((90, 5, 20, 20), x0, y0), (100, 10, 10, 15));
        assert_eq!(clip((x0 + SIZE - 1, y0, 3, 3), x0, y0), (x0 + SIZE - 1, y0, 1, 3));
        assert_eq!(clip((0, 0, 3, 3), x0, y0).2, 0, "fully outside: nothing");
    }
 
    #[test]
    fn the_arrow_points_the_way_the_player_faces() {
        let mut fb = Framebuffer::new(32, 32);
        arrow(&mut fb, 16, 16, Direction::North);
        let lit = |x: i32, y: i32| fb.pixels[(y * 32 + x) as usize] != 0;
        assert!(lit(16, 12), "tip above the centre");
        assert!(!lit(16, 20), "nothing far below it");
        let mut fb = Framebuffer::new(32, 32);
        arrow(&mut fb, 16, 16, Direction::East);
        let lit = |x: i32, y: i32| fb.pixels[(y * 32 + x) as usize] != 0;
        assert!(lit(20, 16) && !lit(12, 16));
    }
}