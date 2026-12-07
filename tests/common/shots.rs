use image::RgbImage;

/// A CSL screenshot, which has each line of the frame twice, with one row per line.
pub fn one_row_per_line(shot: &RgbImage) -> RgbImage {
    let (width, height) = shot.dimensions();
    image::imageops::resize(shot, width, height / 2, image::imageops::FilterType::Nearest)
}
