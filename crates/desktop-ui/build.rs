//! Gives the Windows program its icon and file properties. Other systems take both from the package
//! that `scripts/build-release.sh` makes.

use std::path::{Path, PathBuf};
use std::{env, fs, io};

// The same drawing as in the window and the tray; the tray's part of it is not needed here.
#[allow(dead_code)]
#[path = "src/backend/icon.rs"]
mod icon;

/// The sizes Explorer and the taskbar ask for, in pixels.
const ICON_SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];
const ICON_DIR_LEN: usize = 6;
const ICON_ENTRY_LEN: usize = 16;
const BITMAP_HEADER_LEN: u32 = 40;
const BITS_PER_PIXEL: u16 = 32;

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/backend/icon.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return Ok(());
    }
    let out_dir = env::var_os("OUT_DIR").map(PathBuf::from);
    let icon_path = out_dir.ok_or(io::ErrorKind::NotFound)?.join("app.ico");
    write_ico(&icon_path)?;
    winresource::WindowsResource::new()
        .set_icon(&icon_path.to_string_lossy())
        .compile()
}

fn write_ico(path: &Path) -> io::Result<()> {
    let images = ICON_SIZES.map(|size| (size, bitmap(size)));
    let mut file = Vec::new();
    // ICONDIR: reserved, type 1 (icon), number of images.
    for field in [0, 1, ICON_SIZES.len() as u16] {
        file.extend_from_slice(&field.to_le_bytes());
    }
    let mut offset = ICON_DIR_LEN + ICON_ENTRY_LEN * images.len();
    for (size, image) in &images {
        // A side of 256 is written as 0.
        let side = u8::try_from(*size).unwrap_or(0);
        file.extend_from_slice(&[side, side, 0, 0]);
        file.extend_from_slice(&1u16.to_le_bytes());
        file.extend_from_slice(&BITS_PER_PIXEL.to_le_bytes());
        file.extend_from_slice(&(image.len() as u32).to_le_bytes());
        file.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += image.len();
    }
    for (_, image) in &images {
        file.extend_from_slice(image);
    }
    fs::write(path, file)
}

/// One image as an icon holds it: a header, the pixels from the bottom row up, and an empty mask,
/// because the pixels have their own transparency.
fn bitmap(size: u32) -> Vec<u8> {
    let mut image = Vec::new();
    image.extend_from_slice(&BITMAP_HEADER_LEN.to_le_bytes());
    image.extend_from_slice(&size.to_le_bytes());
    // The height counts the mask too.
    image.extend_from_slice(&(size * 2).to_le_bytes());
    image.extend_from_slice(&1u16.to_le_bytes());
    image.extend_from_slice(&BITS_PER_PIXEL.to_le_bytes());
    image.resize(BITMAP_HEADER_LEN as usize, 0);

    let rgba = icon::render_app_icon_rgba(size);
    for row in rgba.chunks_exact(size as usize * 4).rev() {
        for [red, green, blue, alpha] in row.as_chunks::<4>().0 {
            image.extend_from_slice(&[*blue, *green, *red, *alpha]);
        }
    }
    let mask_row = size.div_ceil(32) * 4;
    image.resize(image.len() + (mask_row * size) as usize, 0);
    image
}
