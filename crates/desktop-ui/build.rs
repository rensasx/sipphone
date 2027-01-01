//! Gives the Windows program its icon and file properties. Other systems take both from the package
//! that `scripts/build-release.sh` makes, which asks here for a picture of the icon.

use std::path::{Path, PathBuf};
use std::{env, fs, io};

// The same drawing as in the window and the tray; the tray's part of it is not needed here.
#[allow(dead_code)]
#[path = "src/backend/icon.rs"]
mod icon;

/// The sizes Explorer and the taskbar ask for, in pixels.
const ICON_SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];
/// Where the build also leaves the icon, when this variable is set.
const ICON_COPY_VAR: &str = "APP_ICON_OUT";
/// Where the build leaves a PNG of the icon, when this variable is set.
const ICON_PICTURE_VAR: &str = "APP_ICON_PNG";
const PICTURE_SIZE: u32 = 1024;
/// The most bytes one uncompressed block of a PNG's data holds.
const STORED_BLOCK_LEN: usize = 0xFFFF;
const ICON_DIR_LEN: usize = 6;
const ICON_ENTRY_LEN: usize = 16;
const BITMAP_HEADER_LEN: u32 = 40;
const BITS_PER_PIXEL: u16 = 32;

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/backend/icon.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-env-changed={ICON_COPY_VAR}");
    println!("cargo:rerun-if-env-changed={ICON_PICTURE_VAR}");
    if let Some(picture) = env::var_os(ICON_PICTURE_VAR) {
        // Runs again when the picture is gone, as for the copy below.
        println!("cargo:rerun-if-changed={}", Path::new(&picture).display());
        fs::write(picture, png(PICTURE_SIZE))?;
    }
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return Ok(());
    }
    let out_dir = env::var_os("OUT_DIR").map(PathBuf::from);
    let icon_path = out_dir.ok_or(io::ErrorKind::NotFound)?.join("app.ico");
    write_ico(&icon_path)?;
    // The installer is built outside Cargo and needs the icon as a file of its own.
    if let Some(copy) = env::var_os(ICON_COPY_VAR) {
        // Runs again when the copy is gone, so that a cached build cannot leave it out.
        println!("cargo:rerun-if-changed={}", Path::new(&copy).display());
        fs::copy(&icon_path, copy)?;
    }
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

/// The icon as a PNG whose data is stored as it is, which needs no library.
fn png(size: u32) -> Vec<u8> {
    let mut rows = Vec::new();
    for row in icon::render_app_icon_rgba(size).chunks_exact(size as usize * 4) {
        // No filter.
        rows.push(0);
        rows.extend_from_slice(row);
    }
    let mut data = vec![0x78, 0x01];
    let blocks = rows.chunks(STORED_BLOCK_LEN);
    let last = blocks.len() - 1;
    for (index, block) in blocks.enumerate() {
        let len = block.len() as u16;
        data.push(u8::from(index == last));
        data.extend_from_slice(&len.to_le_bytes());
        data.extend_from_slice(&(!len).to_le_bytes());
        data.extend_from_slice(block);
    }
    data.extend_from_slice(&adler32(&rows).to_be_bytes());

    let mut header = Vec::new();
    header.extend_from_slice(&size.to_be_bytes());
    header.extend_from_slice(&size.to_be_bytes());
    // 8 bits, RGBA, and the only compression, filter and interlace there are.
    header.extend_from_slice(&[8, 6, 0, 0, 0]);

    let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
    for (name, body) in [(b"IHDR", header), (b"IDAT", data), (b"IEND", Vec::new())] {
        file.extend_from_slice(&(body.len() as u32).to_be_bytes());
        let tagged = [name.as_slice(), &body].concat();
        file.extend_from_slice(&tagged);
        file.extend_from_slice(&crc32(&tagged).to_be_bytes());
    }
    file
}

fn adler32(bytes: &[u8]) -> u32 {
    let (low, high) = bytes.iter().fold((1u32, 0u32), |(low, high), byte| {
        let low = (low + u32::from(*byte)) % 65521;
        (low, (high + low) % 65521)
    });
    (high << 16) | low
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
            (crc >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(crc & 1))
        })
    })
}
