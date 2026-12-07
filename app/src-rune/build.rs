use std::{
    env, fs,
    path::{Path, PathBuf},
};

use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{Options, Tree},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"));
    let logo = read_svg("../src-tauri/icon.svg")?;
    raster(&logo, 256).save_png(output.join("kommit.png"))?;
    raster(&logo, 32).save_png(output.join("kommit-tray.png"))?;

    for shape in ["circle", "pebble", "squircle", "ghost", "droplet", "gem"] {
        let blob = read_svg(&format!("assets/blobs/{shape}.svg"))?;
        raster(&blob, 256).save_png(output.join(format!("blob-{shape}.png")))?;
    }

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_windows_icon(&output, &logo)?;
    }
    Ok(())
}

fn read_svg(path: &str) -> Result<Tree, Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed={path}");
    Tree::from_data(&fs::read(path)?, &Options::default())
        .map_err(|error| format!("parse {path}: {error}").into())
}

fn raster(tree: &Tree, size: u32) -> Pixmap {
    let mut image = Pixmap::new(size, size).expect("valid icon size");
    let source = tree.size();
    let scale = size as f32 / source.width().max(source.height());
    let x = (size as f32 - source.width() * scale) / 2.0;
    let y = (size as f32 - source.height() * scale) / 2.0;
    let transform = Transform::from_row(scale, 0.0, 0.0, scale, x, y);
    resvg::render(tree, transform, &mut image.as_mut());
    image
}

fn embed_windows_icon(output: &Path, logo: &Tree) -> Result<(), Box<dyn std::error::Error>> {
    let mut icons = ico::IconDir::new(ico::ResourceType::Icon);
    for size in [16, 24, 32, 48, 64, 128, 256] {
        let pixels = raster(logo, size).take_demultiplied();
        let image = ico::IconImage::from_rgba_data(size, size, pixels);
        icons.add_entry(ico::IconDirEntry::encode(&image)?);
    }
    let ico_path = output.join("kommit.ico");
    icons.write(fs::File::create(&ico_path)?)?;

    let rc_path = output.join("kommit.rc");
    let ico_path = ico_path.display().to_string().replace('\\', "/");
    fs::write(&rc_path, format!("1 ICON \"{ico_path}\"\n"))?;
    embed_resource::compile(&rc_path, embed_resource::NONE).manifest_optional()?;
    Ok(())
}
