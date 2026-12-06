use crate::map::surfaces::Surface;
use crate::map::{heights, AreaId, Atmosphere, Map, TileType};
use crate::render::textures::{self, TextureId};

const MAX_TILES: usize = 1 << 24;

const TILE_IDS: [TileType; 13] = [
    TileType::Wall,
    TileType::Stalactite,
    TileType::Stalagmite,
    TileType::Floor,
    TileType::DownStairs,
    TileType::Road,
    TileType::Grass,
    TileType::ShallowWater,
    TileType::DeepWater,
    TileType::WoodFloor,
    TileType::Bridge,
    TileType::Gravel,
    TileType::UpStairs,
];

fn tile_to_id(t: TileType) -> u8 {
    match t {
        TileType::Wall => 0,
        TileType::Stalactite => 1,
        TileType::Stalagmite => 2,
        TileType::Floor => 3,
        TileType::DownStairs => 4,
        TileType::Road => 5,
        TileType::Grass => 6,
        TileType::ShallowWater => 7,
        TileType::DeepWater => 8,
        TileType::WoodFloor => 9,
        TileType::Bridge => 10,
        TileType::Gravel => 11,
        TileType::UpStairs => 12,
    }
}

#[derive(Debug)]
pub struct Corrupt(pub &'static str);

pub type DecodeResult<T> = Result<T, Corrupt>;

#[derive(Default)]
pub struct ByteWriter {
    pub buf: Vec<u8>,
}

impl ByteWriter {
    pub fn with_capacity(n: usize) -> Self {
        ByteWriter {
            buf: Vec::with_capacity(n),
        }
    }

    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub fn bool(&mut self, v: bool) {
        self.buf.push(v as u8);
    }

    /// Unsigned LEB128: 7 bits per byte, high bit = "more bytes follow".
    pub fn varint(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.buf.push((v as u8) | 0x80);
            v >>= 7;
        }
        self.buf.push(v as u8);
    }

    pub fn varint_i(&mut self, v: i64) {
        self.varint(((v << 1) ^ (v >> 63)) as u64);
    }

    pub fn bytes(&mut self, b: &[u8]) {
        self.varint(b.len() as u64);
        self.buf.extend_from_slice(b);
    }

    pub fn str(&mut self, s: &str) {
        self.bytes(s.as_bytes());
    }

    pub fn tiles(&mut self, tiles: &[TileType]) {
        let mut i = 0;
        while i < tiles.len() {
            let t = tiles[i];
            let start = i;
            while i < tiles.len() && tiles[i] == t {
                i += 1;
            }
            self.u8(tile_to_id(t));
            self.varint((i - start) as u64);
        }
    }

    pub fn bits(&mut self, bits: &[bool]) {
        let mut current = false;
        let mut i = 0;
        while i < bits.len() {
            let start = i;
            while i < bits.len() && bits[i] == current {
                i += 1;
            }
            self.varint((i - start) as u64);
            current = !current;
        }
    }
}

pub struct ByteReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> ByteReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        ByteReader { data, pos: 0 }
    }

    #[cfg(test)]
    pub fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    pub fn is_empty(&self) -> bool {
        self.pos >= self.data.len()
    }

    pub fn take(&mut self, n: usize) -> DecodeResult<&'a [u8]> {
        let end = self.pos.checked_add(n).ok_or(Corrupt("length overflow"))?;
        let s = self
            .data
            .get(self.pos..end)
            .ok_or(Corrupt("unxpected end of data"))?;
        self.pos = end;
        Ok(s)
    }

    pub fn u8(&mut self) -> DecodeResult<u8> {
        Ok(self.take(1)?[0])
    }

    pub fn bool(&mut self) -> DecodeResult<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Corrupt("invalid bool")),
        }
    }

    pub fn varint(&mut self) -> DecodeResult<u64> {
        let mut v: u64 = 0;
        for shift in (0..64).step_by(7) {
            let b = self.u8()?;
            v |= ((b & 0x7f) as u64) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(Corrupt("varint too long"))
    }

    pub fn varint_i(&mut self) -> DecodeResult<i64> {
        let v = self.varint()?;
        Ok(((v >> 1) as i64) ^ -((v & 1) as i64))
    }

    pub fn usize(&mut self) -> DecodeResult<usize> {
        usize::try_from(self.varint()?).map_err(|_| Corrupt("length too large"))
    }

    pub fn i32(&mut self) -> DecodeResult<i32> {
        i32::try_from(self.varint_i()?).map_err(|_| Corrupt("integer out of range"))
    }

    pub fn bytes(&mut self) -> DecodeResult<&'a [u8]> {
        let n = self.usize()?;
        self.take(n)
    }

    pub fn str(&mut self) -> DecodeResult<String> {
        let b = self.bytes()?;
        String::from_utf8(b.to_vec()).map_err(|_| Corrupt("invalid utf-8"))
    }

    pub fn tiles(&mut self, count: usize) -> DecodeResult<Vec<TileType>> {
        let mut out = Vec::with_capacity(count);
        while out.len() < count {
            let id = self.u8()? as usize;
            let tile = *TILE_IDS.get(id).ok_or(Corrupt("unknown tile type"))?;
            let run = self.usize()?;
            if run == 0 || run > count - out.len() {
                return Err(Corrupt("bad tile run"));
            }
            out.resize(out.len() + run, tile);
        }
        Ok(out)
    }

    pub fn bits(&mut self, count: usize) -> DecodeResult<Vec<bool>> {
        let mut out = Vec::with_capacity(count);
        let mut current = false;
        while out.len() < count {
            let run = self.usize()?;
            if run > count - out.len() {
                return Err(Corrupt("bad bit run"));
            }
            out.resize(out.len() + run, current);
            current = !current;
        }
        Ok(out)
    }
}

pub fn write_map(w: &mut ByteWriter, map: &Map) {
    w.varint_i(map.width as i64);
    w.varint_i(map.height as i64);
    w.varint_i(map.depth as i64);
    w.str(&map.name);
    w.bool(map.outdoors);
    w.tiles(&map.tiles);
    w.bits(&map.revealed_tiles);
    w.bits(&map.visible_tiles);
    w.bits(&map.bloodstains);
    w.varint(u64::from(map.area.0));
    w.varint(map.cells.len() as u64);
    for c in &map.cells {
        w.varint_i(height_code(c.floor));
        w.varint_i(height_code(c.ceil));
    }
    write_surfaces(w, &map.surfaces);
    w.bytes(&map.ambient);
    write_atmosphere(w, &map.atmosphere);
}

fn write_surfaces(w: &mut ByteWriter, surfaces: &[Surface]) {
    let registry = textures::get();
    let mut used: Vec<TextureId> = surfaces.iter().flat_map(|s| [s.floor, s.ceil, s.wall]).collect();
    used.sort_by_key(|id| id.0);
    used.dedup();
    w.varint(used.len() as u64);
    for id in &used {
        w.str(registry.name(*id));
    }
    let index = |id: TextureId| used.binary_search_by_key(&id.0, |u| u.0).unwrap() as u64;
    w.varint(surfaces.len() as u64);
    for s in surfaces {
        w.varint(index(s.floor));
        w.varint(index(s.ceil));
        w.varint(index(s.wall));
    }
}
 
fn read_surfaces(r: &mut ByteReader, count: usize) -> DecodeResult<Vec<Surface>> {
    let names = r.usize()?;
    if names > count.saturating_mul(3) + 1 {
        return Err(Corrupt("too many texture names"));
    }
    // A texture that no longer exists shows as the missing texture.
    let ids = (0..names).map(|_| r.str().map(|n| textures::id(&n))).collect::<DecodeResult<Vec<_>>>()?;
    let n = r.usize()?;
    if n != 0 && n != count {
        return Err(Corrupt("surface count does not match the map"));
    }
    let mut pick = || -> DecodeResult<TextureId> { ids.get(r.usize()?).copied().ok_or(Corrupt("bad texture index")) };
    (0..n).map(|_| Ok(Surface { floor: pick()?, ceil: pick()?, wall: pick()? })).collect()
}
 
fn write_atmosphere(w: &mut ByteWriter, a: &Atmosphere) {
    let rgb = |w: &mut ByteWriter, c: [u8; 3]| c.iter().for_each(|&v| w.u8(v));
    rgb(w, a.fog);
    w.bool(a.sky.is_some());
    if let Some((top, horizon)) = a.sky {
        rgb(w, top);
        rgb(w, horizon);
    }
    w.varint((a.fade_distance * 8.0).round().max(0.0) as u64);
    rgb(w, a.ambient);
}
 
fn read_atmosphere(r: &mut ByteReader) -> DecodeResult<Atmosphere> {
    let rgb = |r: &mut ByteReader| -> DecodeResult<[u8; 3]> { Ok([r.u8()?, r.u8()?, r.u8()?]) };
    let fog = rgb(r)?;
    let sky = if r.bool()? { Some((rgb(r)?, rgb(r)?)) } else { None };
    let fade_distance = r.varint()? as f32 / 8.0;
    let ambient = rgb(r)?;
    Ok(Atmosphere { fog, sky, fade_distance, ambient })
}

const SKY_CODE: i64 = i16::MAX as i64;

fn height_code(h: f32) -> i64 {
    if h.is_infinite() { SKY_CODE } else { (h / heights::STEP).round() as i64}
}

fn height_from_code(code: i64) -> f32 {
    if code == SKY_CODE { heights::SKY } else { code as f32 * heights::STEP }
}

pub fn read_map(r: &mut ByteReader) -> DecodeResult<Map> {
    let width = r.i32()?;
    let height = r.i32()?;
    if width <= 0 || height <= 0 {
        return Err(Corrupt("bad map dimensions"));
    }
    let count = (width as usize)
        .checked_mul(height as usize)
        .filter(|&n| n <= MAX_TILES)
        .ok_or(Corrupt("map too large"))?;
    let depth = r.i32()?;
    let name = r.str()?;
    let outdoors = r.bool()?;
    let tiles = r.tiles(count)?;
    let revealed_tiles = r.bits(count)?;
    let visible_tiles = r.bits(count)?;
    let bloodstains = r.bits(count)?;
    let area = AreaId(u32::try_from(r.varint()?).map_err(|_| Corrupt("bad area id"))?);
    let cell_count = r.usize()?;
    if cell_count != 0 && cell_count != count {
        return Err(Corrupt("height count does not match the map"));
    }
    let mut cells = Vec::with_capacity(cell_count);
    for _ in 0..cell_count {
        let floor = height_from_code(r.varint_i()?);
        let ceil = height_from_code(r.varint_i()?);
        cells.push(heights::Cell { floor, ceil} );
    }
    let surfaces = read_surfaces(r, count)?;
    let ambient = r.bytes()?.to_vec();
    if !ambient.is_empty() && ambient.len() != count {
        return Err(Corrupt("light level count does not match the map"));
    }
    let atmosphere = read_atmosphere(r)?;

    Ok(Map {
        tiles,
        width,
        height,
        revealed_tiles,
        visible_tiles,
        depth,
        bloodstains,
        view_blocked: vec![false; count],
        name,
        outdoors,
        light: vec![crate::engine::RGB::from_f32(0.0, 0.0, 0.0); count],
        area,
        cells,
        surfaces,
        ambient,
        atmosphere
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varints_round_trip() {
        let mut w = ByteWriter::default();
        let vals = [0u64, 1, 127, 128, 300, u32::MAX as u64, u64::MAX];
        let ints = [0i64, -1, 1, -64, 64, i32::MIN as i64, i64::MAX, i64::MIN];
        vals.iter().for_each(|&v| w.varint(v));
        ints.iter().for_each(|&v| w.varint_i(v));
        let mut r = ByteReader::new(&w.buf);
        for &v in &vals {
            assert_eq!(r.varint().unwrap(), v);
        }
        for &v in &ints {
            assert_eq!(r.varint_i().unwrap(), v);
        }
        assert!(r.is_empty());
    }

    #[test]
    fn tile_ids_match_table() {
        for (i, t) in TILE_IDS.iter().enumerate() {
            assert_eq!(tile_to_id(*t) as usize, i);
        }
    }

    #[test]
    fn bits_round_trip() {
        for bits in [
            vec![],
            vec![true],
            vec![false; 10],
            vec![true, true, false, true, false, false],
        ] {
            let mut w = ByteWriter::default();
            w.bits(&bits);
            assert_eq!(ByteReader::new(&w.buf).bits(bits.len()).unwrap(), bits);
        }
    }

    #[test]
    fn truncated_input_is_an_error() {
        let mut map = Map::new(3, 20, 10, "Test");
        map.tiles[5] = TileType::Floor;
        map.revealed_tiles[7] = true;
        let mut w = ByteWriter::default();
        write_map(&mut w, &map);
        for cut in 0..w.buf.len() {
            assert!(read_map(&mut ByteReader::new(&w.buf[..cut])).is_err());
        }
        let back = read_map(&mut ByteReader::new(&w.buf)).unwrap();
        assert!(back.tiles == map.tiles && back.revealed_tiles == map.revealed_tiles);
    }

    #[test]
    fn area_ids_and_heights_round_trip() {
        let mut map = Map::new(2, 4, 3, "Heights");
        map.area = AreaId(7);
        map.cells = (0..12)
            .map(|i| heights::Cell { floor: i as f32 * heights::STEP - 0.5, ceil: if i % 3 == 0 { heights::SKY } else { 1.25 + i as f32 * heights::STEP } })
            .collect();
        let mut w = ByteWriter::default();
        write_map(&mut w, &map);
        let back = read_map(&mut ByteReader::new(&w.buf)).unwrap();
        assert_eq!(back.area, AreaId(7));
        assert_eq!(back.cells, map.cells);
    }
    
    #[test]
    fn textures_light_and_atmosphere_round_trip_by_name() {
        let mut map = Map::new(4, 5, 4, "Dressed");
        crate::map::dress(&mut map, crate::Theme::Dungeon);
        map.surfaces[3].floor = textures::id("marble");
        map.atmosphere.fade_distance = 9.5;
        let mut w = ByteWriter::default();
        write_map(&mut w, &map);
        let back = read_map(&mut ByteReader::new(&w.buf)).unwrap();
        assert_eq!(back.surfaces, map.surfaces);
        assert_eq!(back.ambient, map.ambient);
        assert_eq!(back.atmosphere, map.atmosphere);
        assert_eq!((back.cells.len(), back.ambient.len()), (20, 20));
    }
 
    #[test]
    fn unknown_texture_names_load_as_the_missing_texture() {
        // A save naming a texture this build does not have (say, a PNG since removed).
        let mut w = ByteWriter::default();
        w.varint(2);
        w.str("brick");
        w.str("long_gone");
        w.varint(1);
        for i in [0, 1, 0] {
            w.varint(i);
        }
        let s = read_surfaces(&mut ByteReader::new(&w.buf), 1).unwrap();
        assert_eq!(s[0], Surface { floor: textures::id("brick"), ceil: textures::id(textures::MISSING), wall: textures::id("brick") });
    }
}
