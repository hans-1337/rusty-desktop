// SPDX-License-Identifier: GPL-3.0-only

//! The picture behind all windows.

use std::path::Path;

use desktop::{
    config::{Fit, Look},
    theme::{mix, parse},
};
use image::{RgbaImage, imageops};
use tiny_skia::{
    Color, GradientStop, LinearGradient, Paint, Pixmap, Point, PremultipliedColorU8, SpreadMode,
    Transform,
};

/// Loading a large picture takes a moment, so this runs in its own thread.
pub fn draw(look: &Look, width: u32, height: u32) -> Option<Pixmap> {
    if let Some([red, green, blue, _]) = parse(&look.wallpaper) {
        let mut image = Pixmap::new(width, height)?;
        image.fill(Color::from_rgba8(red, green, blue, 255));
        return Some(image);
    }
    if !look.wallpaper.is_empty() {
        match picture(
            Path::new(&look.wallpaper),
            look.wallpaper_fit,
            width,
            height,
        ) {
            Ok(image) => return image,
            Err(err) => eprintln!("Couldn't open {}: {err}", look.wallpaper),
        }
    }
    gradient(look, width, height)
}

fn picture(file: &Path, fit: Fit, width: u32, height: u32) -> image::ImageResult<Option<Pixmap>> {
    let image = image::ImageReader::open(file)?
        .with_guessed_format()?
        .decode()?;
    let filter = imageops::FilterType::Triangle;
    let image = match fit {
        Fit::Fill => image.resize_to_fill(width, height, filter),
        Fit::Fit => image.resize(width, height, filter),
        Fit::Stretch => image.resize_exact(width, height, filter),
        Fit::Center => image,
    };
    Ok(centered(&image.into_rgba8(), width, height))
}

/// Puts a picture in the middle of a black screen, cuts off what is too much.
fn centered(image: &RgbaImage, width: u32, height: u32) -> Option<Pixmap> {
    let mut screen = Pixmap::new(width, height)?;
    screen.fill(Color::BLACK);
    let left = (width as i64 - image.width() as i64) / 2;
    let top = (height as i64 - image.height() as i64) / 2;
    let pixels = screen.pixels_mut();
    for (x, y, color) in image.enumerate_pixels() {
        let (x, y) = (x as i64 + left, y as i64 + top);
        if !(0..width as i64).contains(&x) || !(0..height as i64).contains(&y) {
            continue;
        }
        let [red, green, blue, opacity] = color.0;
        let part = |value: u8| (value as u16 * opacity as u16 / 255) as u8;
        let color = PremultipliedColorU8::from_rgba(part(red), part(green), part(blue), 255);
        if let Some(color) = color {
            pixels[(y * width as i64 + x) as usize] = color;
        }
    }
    Some(screen)
}

/// Without a picture: from a dark or light tone to the accent color.
fn gradient(look: &Look, width: u32, height: u32) -> Option<Pixmap> {
    let accent = parse(&look.accent).unwrap_or([0x4c, 0xc2, 0xff, 0xff]);
    let (from, to) = match look.dark {
        true => ([0x0c, 0x11, 0x1c, 0xff], 0.45),
        false => ([0xf2, 0xf5, 0xfa, 0xff], 0.55),
    };
    let stop = |position: f32, amount: f32| {
        let [red, green, blue, _] = mix(from, accent, amount);
        GradientStop::new(position, Color::from_rgba8(red, green, blue, 255))
    };
    let mut paint = Paint::default();
    paint.shader = LinearGradient::new(
        Point::from_xy(0.0, 0.0),
        Point::from_xy(width as f32, height as f32),
        vec![stop(0.0, 0.0), stop(0.55, to * 0.35), stop(1.0, to)],
        SpreadMode::Pad,
        Transform::identity(),
    )?;
    let mut image = Pixmap::new(width, height)?;
    let area = tiny_skia::Rect::from_xywh(0.0, 0.0, width as f32, height as f32)?;
    image.fill_rect(area, &paint, Transform::identity(), None);
    Some(image)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_fit_fills_the_screen() {
        let folder = std::env::temp_dir().join(format!("wallpaper-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("a.png");
        let red = image::Rgba([200, 0, 0, 255]);
        RgbaImage::from_pixel(8, 4, red).save(&file).unwrap();
        let corner_and_middle = |fit| {
            let image = picture(&file, fit, 20, 20).unwrap().unwrap();
            assert_eq!((image.width(), image.height()), (20, 20));
            (image.pixels()[0].red(), image.pixels()[210].red())
        };
        assert_eq!(corner_and_middle(Fit::Fill), (200, 200));
        assert_eq!(corner_and_middle(Fit::Stretch), (200, 200));
        assert_eq!(corner_and_middle(Fit::Fit), (0, 200));
        assert_eq!(corner_and_middle(Fit::Center), (0, 200));
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(gradient(&Look::default(), 4, 4).is_some());
    }
}
