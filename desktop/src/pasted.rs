//! An image pasted in a field that takes files: written as a PNG in a folder of
//! this run of the app, which goes with it.

use std::fs;
use std::io::{BufWriter, Error};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder};

/// The folder, once there is one, and how many images it had.
static FOLDER: Mutex<Option<(PathBuf, u32)>> = Mutex::new(None);

/// Where the image is now. Each has a folder of its own, to be named as a
/// browser names it.
pub fn write(image: &arboard::ImageData) -> Result<PathBuf, Error> {
    let folder = {
        let mut kept = FOLDER.lock().unwrap_or_else(PoisonError::into_inner);
        let (folder, count) = match kept.take() {
            Some(known) => known,
            None => (own_folder()?, 0),
        };
        let one = folder.join(count.to_string());
        *kept = Some((folder, count + 1));
        one
    };
    crate::folders::make(&folder)?;
    let path = folder.join("image.png");
    let file = BufWriter::new(fs::File::create(&path)?);
    PngEncoder::new_with_quality(file, CompressionType::Fast, FilterType::Adaptive)
        .write_image(
            &image.bytes,
            u32::try_from(image.width).map_err(Error::other)?,
            u32::try_from(image.height).map_err(Error::other)?,
            ExtendedColorType::Rgba8,
        )
        .map_err(Error::other)?;
    Ok(path)
}

/// A new folder, for this user alone, whose name nobody can guess.
fn own_folder() -> Result<PathBuf, Error> {
    let mut name = [0; 8];
    getrandom::fill(&mut name).map_err(Error::other)?;
    let folder = std::env::temp_dir().join(format!("orbit-{:016x}", u64::from_ne_bytes(name)));
    crate::folders::make(&folder)?;
    Ok(folder)
}

/// The app closes: what was pasted goes.
pub fn forget() {
    let kept = FOLDER.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some((folder, _)) = kept {
        if let Err(error) = fs::remove_dir_all(&folder) {
            eprintln!("{} is left: {error}", folder.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_is_written_then_forgotten() {
        let pixels = arboard::ImageData {
            width: 2,
            height: 1,
            bytes: vec![255, 0, 0, 255, 0, 0, 255, 128].into(),
        };
        let first = write(&pixels).unwrap();
        let second = write(&pixels).unwrap();
        assert_ne!(first, second);
        assert_eq!(second.file_name().unwrap(), "image.png");
        let read = image::open(&first).unwrap().to_rgba8();
        assert_eq!(read.dimensions(), (2, 1));
        assert_eq!(read.into_raw(), pixels.bytes.as_ref());
        forget();
        assert!(!first.exists() && !second.exists());
    }
}
