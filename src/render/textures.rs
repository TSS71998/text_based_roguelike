use std::collections::HashMap;
use std::sync::OnceLock;

pub const SIZE: usize = 64;
const MASK: usize = SIZE - 1;

pub struct Texture {
    pub px: Vec<u32>
}

impl Texture {
    #[inline]
    pub fn at(&self, u: usize, v: usize) -> u32 {
        self.px[(v & MASK) * SIZE + (u & MASK)]
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct TextureId(pub u16);

#[derive(Default)]
pub struct Textures {
    list: Vec<Texture>,
    names: Vec<String>,
    by_name: HashMap<String, TextureId>
}

impl Textures {
    pub fn get(&self, id: TextureId) -> &Texture {
        self.list.get(id.0 as usize).unwrap_or(&self.list[0])
    }

    pub fn find(&self, name: &str) -> Option<TextureId> {
        self.by_name.get(name).copied()
    }

    pub fn name(&self, id: TextureId) -> &str {
        self.names.get(id.0 as usize).map_or(MISSING, |n| n.as_str())
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    fn add(&mut self, name: &str, texture: Texture) {
        match self.find(name) {
            Some(id) => self.list[id.0 as usize] = texture,
            None => {
                self.by_name.insert(name.to_string(), TextureId(self.list.len() as u16));
                self.list.push(texture);
                self.names.push(name.to_string());
            }
        }
    }
}

pub const MISSING: &str = "missing";

pub fn id(name: &str) -> TextureId {
    get().find(name).unwrap_or_default()
}

include!(concat!(env!("OUT_DIR"), "/bundled_textures.rs"));

pub fn from_png(data: &[u8]) -> Result<Texture, String> {
    let img = crate::engine::png::decode(data)?;
    if img.width == 0 || img.height == 0 {
        return Err("empty image".into())
    }
    let px = (0..SIZE * SIZE)
        .map(|i| {
            let (x, y) = (i % SIZE * img.width / SIZE, i / SIZE * img.height / SIZE);
            let p = &img.rgba[(y * img.width + x) * 4..];
            (u32::from(p[0]) << 16) | (u32::from(p[1]) << 8) | u32::from(p[2])
        })
        .collect();
    Ok(Texture { px })
}

fn registry() -> Textures {
    let mut textures = Textures::default();
    textures.add(MISSING, make(|x, y| if (x / 8 + y / 8) % 2 == 0 { 0xFF00FF } else { 0x200020 }));
    let b = build();
    for (name, texture) in [
        ("brick", b.brick),
        ("stone", b.stone),
        ("planks_wall", b.planks_wall),
        ("hedge", b.hedge),
        ("door", b.door),
        ("flagstone", b.flagstone),
        ("cave_floor", b.cave_floor),
        ("dirt", b.dirt),
        ("cobble", b.cobble),
        ("grass", b.grass),
        ("gravel", b.gravel),
        ("water", b.water),
        ("planks_floor", b.planks_floor),
        ("stairs_down", b.stairs_down),
        ("stairs_up", b.stairs_up),
        ("ceiling_stone", b.ceiling_stone),
        ("ceiling_cave", b.ceiling_cave),
    ] {
        textures.add(name, texture);
    }
    for (name, data) in BUNDLED {
        match from_png(data) {
            Ok(texture) => textures.add(name, texture),
            Err(e) => crate::engine::log(&format!("texture {name}.png: {e}")),
        }
    }
    textures
}

struct Builtins {
    pub brick: Texture,
    pub stone: Texture,
    pub planks_wall: Texture,
    pub hedge: Texture,
    pub door: Texture,
    pub flagstone: Texture,
    pub cave_floor: Texture,
    pub dirt: Texture,
    pub cobble: Texture,
    pub grass: Texture,
    pub gravel: Texture,
    pub water: Texture,
    pub planks_floor: Texture,
    pub stairs_down: Texture,
    pub stairs_up: Texture,
    pub ceiling_stone: Texture,
    pub ceiling_cave: Texture,
}

pub fn get() -> &'static Textures {
    static TEXTURES: OnceLock<Textures> = OnceLock::new();
    TEXTURES.get_or_init(registry)
}

fn hash(x: i32, y: i32, seed: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x27D4_EB2D) ^ (y as u32).wrapping_mul(0x1656_67B1) ^ seed.wrapping_mul(0x9E37_79B9);
    h = (h ^ (h >> 15)).wrapping_mul(0x85EB_CA6B);
    h = (h ^ (h >> 13)).wrapping_mul(0xC2B2_AE35);
    h ^ (h >> 16)
}

fn rnd(x: i32, y: i32, seed: u32) -> f32 {
    (hash(x, y, seed) & 0xFFFF) as f32 / 65535.0
}

fn value(x: f32, y: f32, cells: i32, seed: u32) -> f32 {
    let scale = cells as f32 / SIZE as f32;
    let (fx, fy) = (x * scale, y * scale);
    let (x0, y0) = (fx.floor() as i32, fy.floor() as i32);
    let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
    let (sx, sy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
    let c = |x: i32, y: i32| rnd(x.rem_euclid(cells), y.rem_euclid(cells), seed);
    let top = c(x0, y0) + (c(x0 + 1, y0) - c(x0, y0)) * sx;
    let bottom = c(x0, y0 + 1) + (c(x0 + 1, y0 + 1) - c(x0, y0 + 1)) * sx;
    top + (bottom - top) * sy
}

fn fbm(x: f32, y: f32, seed: u32) -> f32 {
    (value(x, y, 4, seed) * 0.5 + value(x, y, 8, seed + 1) * 0.3 + value(x, y, 16, seed + 2) * 0.2).clamp(0.0, 1.0)
}

fn rgb(r: f32, g: f32, b: f32) -> u32 {
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    (c(r) << 16) | (c(g) << 8) | c(b)
}

fn tint(base: (f32, f32, f32), k: f32) -> u32 {
    rgb(base.0 * k, base.1 * k, base.2 * k)
}

fn make(f: impl Fn(usize, usize) -> u32) -> Texture {
    let mut px = Vec::with_capacity(SIZE * SIZE);
    for y in 0..SIZE {
        for x in 0..SIZE {
            px.push(f(x,y));
        }
    }
    Texture { px }
}

fn bond(x: usize, y: usize, block_w: usize, row_h: usize) -> (i32, i32, usize) {
    let row = y / row_h;
    let shifted = (x + if row % 2 == 1 { block_w / 2 } else { 0 }) % SIZE;
    let col = shifted / block_w;
    let (in_x, in_y) = (shifted % block_w, y % row_h);
    let edge = in_x.min(block_w - 1 - in_x).min(in_y).min(row_h - 1 - in_y);
    (col as i32, row as i32, edge)
}

fn build() -> Builtins {
    Builtins {
        brick: make(|x, y| {
            let (bx, by, edge) = bond(x, y, 16, 8);
            if edge == 0 {
                return tint((0.42, 0.39, 0.35), 0.8 + rnd(x as i32, y as i32, 1) * 0.2);
            }
            let k = 0.75 + rnd(bx, by, 2) * 0.35 - fbm(x as f32, y as f32, 3) * 0.25 + rnd(x as i32, y as i32, 4) * 0.08;
            let k = if edge == 1 { k * 0.85 } else { k };
            tint((0.55, 0.24, 0.16), k)
        }),
        stone: make(|x, y| {
            let (bx, by, edge) = bond(x, y, 32, 16);
            let n = fbm(x as f32, y as f32, 10);
            if edge == 0 {
                return tint((0.18, 0.18, 0.19), 1.0);
            }
            let k = 0.65 + rnd(bx, by, 11) * 0.25 + n * 0.3 - if edge == 1 { 0.12 } else { 0.0 };
            tint((0.58, 0.57, 0.53), k)
        }),
        planks_wall: make(|x, y| {
            let plank = x / 16;
            let in_x = x % 16;
            if in_x == 0 {
                return tint((0.15, 0.09, 0.05), 1.0);
            }
            let grain = (value(x as f32 * 4.0, y as f32 * 0.5, 8, 20 + plank as u32) * 0.5 + 0.5)
                * (0.85 + 0.15 * ((y as f32 * 0.4 + rnd(plank as i32, 0, 21) * 6.0).sin() * 0.5 + 0.5));
            let nail = (in_x == 8) && (y % 32 == 4);
            if nail {
                return tint((0.2, 0.2, 0.2), 1.0);
            }
            tint((0.52, 0.34, 0.18), 0.65 + grain * 0.45 + rnd(plank as i32, 1, 22) * 0.15)
        }),
        hedge: make(|x, y| {
            let n = fbm(x as f32, y as f32, 30);
            let leaf = rnd(x as i32 / 2, y as i32 / 2, 31);
            let k = 0.45 + n * 0.5 + if leaf > 0.9 { 0.35 } else { 0.0 };
            let trunk = (x % 32 < 3) && rnd(x as i32 / 32, 0, 32) > 0.4 && y > 20;
            if trunk {
                return tint((0.30, 0.20, 0.12), 0.6 + n * 0.3);
            }
            tint((0.16, 0.40, 0.14), k)
        }),
        door: make(|x, y| {
            let frame = !(4..SIZE - 4).contains(&x) || y < 4;
            if frame {
                return tint((0.30, 0.20, 0.12), 0.8 + rnd(x as i32, y as i32, 40) * 0.2);
            }
            let band = (y % 24 < 3) && y > 8;
            if band {
                return tint((0.32, 0.32, 0.34), 0.8 + rnd(x as i32, y as i32, 41) * 0.3);
            }
            if (44..48).contains(&x) && (30..36).contains(&y) {
                return tint((0.75, 0.62, 0.25), 1.0); // handle
            }
            let plank = (x - 4) / 14;
            let k = if (x - 4) % 14 == 0 { 0.4 } else { 0.7 + value(x as f32 * 3.0, y as f32 * 0.5, 8, 42) * 0.35 + rnd(plank as i32, 0, 43) * 0.1 };
            tint((0.55, 0.36, 0.18), k)
        }),
        flagstone: make(|x, y| {
            let (bx, by, edge) = bond(x, y, 32, 32);
            if edge == 0 {
                return tint((0.12, 0.12, 0.12), 1.0);
            }
            let k = 0.55 + rnd(bx, by, 50) * 0.2 + fbm(x as f32, y as f32, 51) * 0.3;
            tint((0.50, 0.48, 0.45), k)
        }),
        cave_floor: make(|x, y| {
            let n = fbm(x as f32, y as f32, 60);
            let pebble = rnd(x as i32, y as i32, 61) > 0.97;
            tint((0.42, 0.38, 0.32), 0.5 + n * 0.5 + if pebble { 0.25 } else { 0.0 })
        }),
        dirt: make(|x, y| {
            let n = fbm(x as f32, y as f32, 65);
            tint((0.40, 0.30, 0.18), 0.55 + n * 0.45 + rnd(x as i32, y as i32, 66) * 0.1)
        }),
        cobble: make(|x, y| {
            // Voronoi stones: each 16px cell holds one jittered centre.
            let (cx, cy) = (x as i32 / 16, y as i32 / 16);
            let mut best = (f32::MAX, f32::MAX, 0u32);
            for oy in -1..=1 {
                for ox in -1..=1 {
                    let (gx, gy) = (cx + ox, cy + oy);
                    let id = hash(gx.rem_euclid(4), gy.rem_euclid(4), 70);
                    let px = gx as f32 * 16.0 + 3.0 + (id & 0xF) as f32 * 0.6;
                    let py = gy as f32 * 16.0 + 3.0 + ((id >> 4) & 0xF) as f32 * 0.6;
                    let d = ((x as f32 - px).powi(2) + (y as f32 - py).powi(2)).sqrt();
                    if d < best.0 {
                        best = (d, best.0, id);
                    } else if d < best.1 {
                        best.1 = d;
                    }
                }
            }
            if best.1 - best.0 < 1.5 {
                return tint((0.15, 0.14, 0.12), 1.0);
            }
            tint((0.50, 0.47, 0.42), 0.6 + ((best.2 >> 8) & 0xFF) as f32 / 255.0 * 0.3 + rnd(x as i32, y as i32, 71) * 0.1)
        }),
        grass: make(|x, y| {
            let n = fbm(x as f32, y as f32, 80);
            let blade = value(x as f32 * 3.0, y as f32 * 0.7, 16, 81);
            tint((0.22, 0.48, 0.18), 0.45 + n * 0.35 + blade * 0.3)
        }),
        gravel: make(|x, y| {
            let speck = rnd(x as i32 / 2, y as i32 / 2, 90);
            tint((0.52, 0.50, 0.46), 0.45 + speck * 0.45 + fbm(x as f32, y as f32, 91) * 0.15)
        }),
        water: make(|x, y| {
            let wave = ((x as f32 / SIZE as f32 * std::f32::consts::TAU * 2.0).sin()
                + (y as f32 / SIZE as f32 * std::f32::consts::TAU * 3.0 + x as f32 * 0.05).sin()) * 0.25 + 0.5;
            tint((0.12, 0.30, 0.55), 0.6 + wave * 0.3 + fbm(x as f32, y as f32, 100) * 0.2)
        }),
        planks_floor: make(|x, y| {
            let plank = y / 16;
            if y % 16 == 0 {
                return tint((0.15, 0.09, 0.05), 1.0);
            }
            let grain = value(x as f32 * 0.5, y as f32 * 4.0, 8, 110 + plank as u32);
            tint((0.50, 0.33, 0.18), 0.6 + grain * 0.35 + rnd(plank as i32, 0, 111) * 0.15)
        }),
        stairs_down: make(|x, y| {
            // Steps descending away: bands getting darker, with lit edges.
            let step = y / 12;
            if y % 12 == 0 {
                return tint((0.75, 0.72, 0.65), 1.0);
            }
            tint((0.45, 0.43, 0.40), (1.0 - step as f32 * 0.14).max(0.2) * (0.85 + rnd(x as i32, y as i32, 120) * 0.15))
        }),
        stairs_up: make(|x, y| {
            let step = y / 12;
            if y % 12 == 11 {
                return tint((0.20, 0.19, 0.17), 1.0);
            }
            tint((0.55, 0.53, 0.48), (0.55 + step as f32 * 0.09) * (0.85 + rnd(x as i32, y as i32, 121) * 0.15))
        }),
        ceiling_stone: make(|x, y| {
            let (bx, by, edge) = bond(x, y, 32, 32);
            if edge == 0 {
                return tint((0.06, 0.06, 0.06), 1.0);
            }
            tint((0.30, 0.29, 0.28), 0.6 + rnd(bx, by, 130) * 0.15 + fbm(x as f32, y as f32, 131) * 0.25)
        }),
        ceiling_cave: make(|x, y| {
            let n = fbm(x as f32, y as f32, 140);
            tint((0.33, 0.32, 0.30), 0.4 + n * 0.6)
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn textures_are_full_size_and_not_flat() {
        let t = get();
        for name in ["brick", "stone", "cobble", "water", "door"] {
            let tex = t.get(id(name));
            assert_eq!(tex.px.len(), SIZE * SIZE, "{name}");
            let distinct: std::collections::HashSet<u32> = tex.px.iter().copied().collect();
            assert!(distinct.len() > 20, "{name} has only {} colours", distinct.len());
        }
        let brick = t.get(id("brick"));
        assert_eq!(brick.at(SIZE, SIZE), brick.at(0, 0), "wraps");
    }

    #[test]
    fn value_noise_tiles() {
        for i in 0..SIZE {
            let a = value(0.0, i as f32, 8, 5);
            let b = value(SIZE as f32, i as f32, 8, 5);
            assert!((a - b).abs() < 1e-5);
        }
    }

    #[test]
    fn textures_are_found_by_name_and_unknown_names_show_the_missing_texture() {
        let t = get();
        let brick = id("brick");
        assert_eq!(t.name(brick), "brick");
        assert_ne!(brick, id("stone"));
        assert_eq!(id("no such texture"), id(MISSING));
        assert_eq!(t.get(id(MISSING)).at(0, 0), 0xFF00FF);
    }
 
    #[test]
    fn bundled_pngs_are_registered() {
        for (name, _) in BUNDLED {
            let tid = get().find(name).unwrap_or_else(|| panic!("{name} not registered"));
            assert_ne!(get().get(tid).at(0, 0), 0xFF00FF, "{name} decoded");
        }
    }
 
    #[test]
    fn pngs_of_any_size_become_64_square_textures() {
        // A 2x2 PNG: red, green / blue, white. Scaled up, each quarter is one colour.
        let rgba = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255];
        let tex = from_png(&crate::engine::png::encode(2, 2, &rgba)).unwrap();
        assert_eq!((tex.at(0, 0), tex.at(63, 0), tex.at(0, 63), tex.at(63, 63)), (0xFF0000, 0x00FF00, 0x0000FF, 0xFFFFFF));
        assert!(from_png(b"not a png").is_err());
    }
}