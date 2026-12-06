//! Bundles the PNG textures in `resources/textures` into the game, so they work everywhere
//! (including the web build, which cannot read files). Each `name.png` becomes the texture
//! `name`; see `src/render/textures.rs`.
 
use std::fmt::Write as _;
use std::path::Path;
use std::{env, fs};
 
fn main() {
    let dir = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("resources/textures");
    // Re-run when a texture is added, removed or changed.
    println!("cargo:rerun-if-changed={}", dir.display());
 
    let mut files: Vec<_> = fs::read_dir(&dir)
        .map(|entries| {
            entries
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("png")))
                .collect()
        })
        .unwrap_or_default();
    files.sort();
 
    let mut out = String::from("/// PNG textures bundled at build time: (name, file bytes).\npub static BUNDLED: &[(&str, &[u8])] = &[\n");
    for path in &files {
        println!("cargo:rerun-if-changed={}", path.display());
        let name = path.file_stem().unwrap().to_string_lossy();
        writeln!(out, "    ({name:?}, include_bytes!({:?})),", path.display().to_string()).unwrap();
    }
    out.push_str("];\n");
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("bundled_textures.rs"), out).unwrap();
}