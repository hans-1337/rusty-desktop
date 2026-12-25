// SPDX-License-Identifier: GPL-3.0-only

//! Draws shapes, text and pictures.
//!
//! All positions are in pixels as the settings use them. On a screen with small
//! pixels, `scale` is how many real ones each of them has.

use std::{collections::HashMap, fs::File, process::Command};

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use anyhow::{Context, Result};
use tiny_skia::{
    FillRule, FilterQuality, Paint, PathBuilder, Pixmap, PixmapPaint, PixmapRef, Stroke, Transform,
};

use crate::theme::Color;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn middle(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    pub fn contains(&self, (x, y): (f32, f32)) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    /// The same area without its edges.
    pub fn inset(&self, by: f32) -> Self {
        Rect::new(
            self.x + by,
            self.y + by,
            (self.w - 2.0 * by).max(0.0),
            (self.h - 2.0 * by).max(0.0),
        )
    }
    pub fn overlap(&self, other: &Rect) -> Rect {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let w = (self.right().min(other.right()) - x).max(0.0);
        let h = (self.bottom().min(other.bottom()) - y).max(0.0);
        Rect::new(x, y, w, h)
    }
}

pub struct Canvas {
    pub image: Pixmap,
    pub scale: f32,
    /// The position of the top left corner.
    origin: (f32, f32),
}

impl Canvas {
    pub fn new(area: Rect, scale: f32) -> Self {
        let size = |length: f32| ((length * scale).round() as u32).clamp(1, 16384);
        Canvas {
            image: Pixmap::new(size(area.w), size(area.h)).expect("the size isn't zero"),
            scale,
            origin: (area.x, area.y),
        }
    }

    pub fn area(&self) -> Rect {
        Rect::new(
            self.origin.0,
            self.origin.1,
            self.image.width() as f32 / self.scale,
            self.image.height() as f32 / self.scale,
        )
    }

    fn transform(&self) -> Transform {
        Transform::from_translate(-self.origin.0, -self.origin.1).post_scale(self.scale, self.scale)
    }

    fn is_visible(&self, area: Rect) -> bool {
        let overlap = self.area().overlap(&area);
        overlap.w > 0.0 && overlap.h > 0.0
    }

    pub fn fill(&mut self, area: Rect, radius: f32, color: Color) {
        if color[3] == 0 || !self.is_visible(area) {
            return;
        }
        if let Some(path) = rounded(area, radius) {
            let transform = self.transform();
            self.image
                .fill_path(&path, &paint(color), FillRule::Winding, transform, None);
        }
    }

    /// A line of one pixel along the inside of the edge.
    pub fn outline(&mut self, area: Rect, radius: f32, width: f32, color: Color) {
        if !self.is_visible(area) {
            return;
        }
        let half = width / 2.0;
        if let Some(path) = rounded(area.inset(half), (radius - half).max(0.0)) {
            let stroke = Stroke {
                width,
                ..Default::default()
            };
            let transform = self.transform();
            self.image
                .stroke_path(&path, &paint(color), &stroke, transform, None);
        }
    }

    /// Draws a picture as large as `area`.
    pub fn photo(&mut self, area: Rect, picture: PixmapRef) {
        let (width, height) = (picture.width() as f32, picture.height() as f32);
        let transform = self
            .transform()
            .pre_translate(area.x, area.y)
            .pre_scale(area.w / width, area.h / height);
        let paint = PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..Default::default()
        };
        self.image
            .draw_pixmap(0, 0, picture, &paint, transform, None);
    }

    /// Draws a picture that has the right size for this screen already.
    pub fn picture(&mut self, x: f32, y: f32, picture: PixmapRef) {
        let place = |value: f32, origin: f32| ((value - origin) * self.scale).round() as i32;
        self.image.draw_pixmap(
            place(x, self.origin.0),
            place(y, self.origin.1),
            picture,
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }

    /// `middle` is the height of the middle of the capital letters.
    pub fn text(&mut self, fonts: &mut Fonts, text: &str, style: Style, x: f32, middle: f32) {
        let size = style.size * self.scale;
        let mut x = (x - self.origin.0) * self.scale;
        let baseline =
            ((middle - self.origin.1) * self.scale + fonts.capital_height(size) / 2.0).round();
        if baseline < -size || baseline > self.image.height() as f32 + size {
            return;
        }
        let (width, height) = (self.image.width() as i32, self.image.height() as i32);
        let [red, green, blue, opacity] = style.color;
        let pixels = self.image.data_mut();
        for char in text.chars() {
            let (glyph, advance) = fonts.glyph(char, style.bold, size, x.fract());
            let left = x.floor() as i32;
            x += advance;
            let Some(glyph) = glyph else { continue };
            for (index, coverage) in glyph.coverage.iter().enumerate() {
                let px = left + glyph.left + (index % glyph.width) as i32;
                let py = baseline as i32 + glyph.top + (index / glyph.width) as i32;
                if *coverage == 0 || !(0..width).contains(&px) || !(0..height).contains(&py) {
                    continue;
                }
                let alpha = *coverage as u32 * opacity as u32 / 255;
                let start = ((py * width + px) * 4) as usize;
                let pixel = &mut pixels[start..start + 4];
                for (old, new) in pixel.iter_mut().zip([red, green, blue, 255]) {
                    *old = ((*old as u32 * (255 - alpha) + new as u32 * alpha + 127) / 255) as u8;
                }
            }
        }
    }
}

fn paint([red, green, blue, opacity]: Color) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(red, green, blue, opacity);
    paint
}

fn rounded(area: Rect, radius: f32) -> Option<tiny_skia::Path> {
    let Rect { x, y, w, h } = area;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = radius.min(w / 2.0).min(h / 2.0);
    let mut path = PathBuilder::new();
    if r <= 0.0 {
        path.push_rect(tiny_skia::Rect::from_xywh(x, y, w, h)?);
        return path.finish();
    }
    let (right, bottom) = (x + w, y + h);
    // How far the control points of a curve are from the corner of a circle.
    let k = r * 0.4477;
    path.move_to(x + r, y);
    path.line_to(right - r, y);
    path.cubic_to(right - k, y, right, y + k, right, y + r);
    path.line_to(right, bottom - r);
    path.cubic_to(right, bottom - k, right - k, bottom, right - r, bottom);
    path.line_to(x + r, bottom);
    path.cubic_to(x + k, bottom, x, bottom - k, x, bottom - r);
    path.line_to(x, y + r);
    path.cubic_to(x, y + k, x + k, y, x + r, y);
    path.close();
    path.finish()
}

#[derive(Clone, Copy)]
pub struct Style {
    pub size: f32,
    pub bold: bool,
    pub color: Color,
}

pub struct Fonts {
    /// The normal and the bold font, then others for unusual characters.
    faces: Vec<FontRef<'static>>,
    /// The face for characters that the first one doesn't have.
    others: HashMap<char, usize>,
    /// Finished characters, by face, character, size and position in a pixel.
    glyphs: HashMap<(usize, u16, u32, u8), Option<Glyph>>,
}

struct Glyph {
    left: i32,
    top: i32,
    width: usize,
    coverage: Vec<u8>,
}

impl Fonts {
    pub fn new(family: &str) -> Result<Self> {
        let normal = load_font(family)?;
        let bold = load_font(&format!("{family}:semibold")).unwrap_or_else(|_| normal.clone());
        Ok(Fonts {
            faces: vec![normal, bold],
            others: HashMap::new(),
            glyphs: HashMap::new(),
        })
    }

    fn face(&mut self, char: char, bold: bool) -> usize {
        if self.faces[bold as usize].glyph_id(char).0 != 0 || char.is_control() {
            return bold as usize;
        }
        if let Some(face) = self.others.get(&char) {
            return *face;
        }
        let known = (2..self.faces.len()).find(|face| self.faces[*face].glyph_id(char).0 != 0);
        let face =
            known.unwrap_or_else(
                || match load_font(&format!("sans:charset={:x}", char as u32)) {
                    Ok(font) if font.glyph_id(char).0 != 0 => {
                        self.faces.push(font);
                        self.faces.len() - 1
                    }
                    _ => 0,
                },
            );
        self.others.insert(char, face);
        face
    }

    /// ab_glyph measures the height of a whole line, sizes are usually per em.
    fn px_scale(&self, face: usize, size: f32) -> PxScale {
        let font = &self.faces[face];
        let em = font.units_per_em().unwrap_or(1000.0);
        PxScale::from(size * font.height_unscaled() / em)
    }

    fn capital_height(&self, size: f32) -> f32 {
        let scale = self.px_scale(0, size);
        let font = self.faces[0].as_scaled(scale);
        font.outline_glyph(font.glyph_id('H').with_scale(scale))
            .map_or(size * 0.7, |glyph| -glyph.px_bounds().min.y)
    }

    fn glyph(&mut self, char: char, bold: bool, size: f32, offset: f32) -> (Option<&Glyph>, f32) {
        let face = self.face(char, bold);
        let scale = self.px_scale(face, size);
        // Two positions in a pixel are enough for even spacing.
        let half = (offset >= 0.5) as u8;
        // The cache would grow without end if sizes changed all the time.
        if self.glyphs.len() > 4000 {
            self.glyphs.clear();
        }
        let font = self.faces[face].as_scaled(scale);
        let id = font.glyph_id(char);
        let advance = font.h_advance(id);
        let glyph = self
            .glyphs
            .entry((face, id.0, size.to_bits(), half))
            .or_insert_with(|| {
                let position = point(half as f32 * 0.5, 0.0);
                let outline = font.outline_glyph(id.with_scale_and_position(scale, position))?;
                let bounds = outline.px_bounds();
                let (width, height) = (bounds.width() as usize, bounds.height() as usize);
                let mut coverage = vec![0; width * height];
                outline.draw(|x, y, value| {
                    if let Some(pixel) = coverage.get_mut(y as usize * width + x as usize) {
                        *pixel = (value.clamp(0.0, 1.0) * 255.0) as u8;
                    }
                });
                (width > 0).then_some(Glyph {
                    left: bounds.min.x as i32,
                    top: bounds.min.y as i32,
                    width,
                    coverage,
                })
            });
        (glyph.as_ref(), advance)
    }

    pub fn width(&mut self, text: &str, size: f32, bold: bool) -> f32 {
        text.chars()
            .map(|char| {
                let face = self.face(char, bold);
                let font = self.faces[face].as_scaled(self.px_scale(face, size));
                font.h_advance(font.glyph_id(char))
            })
            .sum()
    }

    /// Cuts a text that is too long, and ends it with "…".
    pub fn shorten(&mut self, text: &str, size: f32, bold: bool, width: f32) -> String {
        if self.width(text, size, bold) <= width {
            return text.into();
        }
        let mut result = String::new();
        let mut used = self.width("…", size, bold);
        for char in text.chars() {
            used += self.width(char.encode_utf8(&mut [0; 4]), size, bold);
            if used > width {
                break;
            }
            result.push(char);
        }
        result.truncate(result.trim_end().len());
        result.push('…');
        result
    }

    /// Splits a text into lines. Also splits words that are too long for one,
    /// like web addresses.
    pub fn wrap_all(&mut self, text: &str, style: Style, width: f32) -> Vec<String> {
        let mut lines = vec![String::new()];
        for word in text.split_whitespace() {
            let last = lines.last_mut().unwrap();
            let longer = format!("{last}{}{word}", if last.is_empty() { "" } else { " " });
            if self.width(&longer, style.size, style.bold) <= width {
                *last = longer;
                continue;
            }
            let mut line = String::new();
            let mut used = 0.0;
            for char in word.chars() {
                let size = self.width(char.encode_utf8(&mut [0; 4]), style.size, style.bold);
                if used + size > width && !line.is_empty() {
                    lines.push(std::mem::take(&mut line));
                    used = 0.0;
                }
                line.push(char);
                used += size;
            }
            lines.push(line);
        }
        lines.retain(|line| !line.is_empty());
        lines
    }

    /// Splits a text into lines.
    pub fn wrap(&mut self, text: &str, size: f32, width: f32) -> Vec<String> {
        let mut lines = vec![String::new()];
        for word in text.split_whitespace() {
            let line = lines.last_mut().unwrap();
            let longer = match line.is_empty() {
                true => word.to_string(),
                false => format!("{line} {word}"),
            };
            if line.is_empty() || self.width(&longer, size, false) <= width {
                *line = longer;
            } else {
                lines.push(word.into());
            }
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_words_are_split() {
        let mut fonts = Fonts::new("sans").unwrap();
        let style = Style {
            size: 13.0,
            bold: false,
            color: [0; 4],
        };
        let text = "see https://example.org/a/very/long/address/without/any/space now";
        let lines = fonts.wrap_all(text, style, 100.0);
        assert!(lines.len() > 3);
        for line in &lines {
            assert!(fonts.width(line, 13.0, false) <= 100.0, "{line}");
        }
        assert_eq!(lines.concat().replace(' ', ""), text.replace(' ', ""));
        assert_eq!(fonts.wrap_all("a b", style, 100.0), ["a b"]);
        // Not even one character fits, but it has to end.
        assert_eq!(fonts.wrap_all("abc", style, 1.0), ["a", "b", "c"]);
    }
}

/// Asks the system (fontconfig) for a font. It answers with the most similar
/// one if that font isn't installed.
fn load_font(pattern: &str) -> Result<FontRef<'static>> {
    let output = Command::new("fc-match")
        .args(["-f", "%{index}\n%{file}", pattern])
        .output()
        .context("Couldn't run fc-match")?;
    let output = String::from_utf8(output.stdout)?;
    let (index, file) = output.split_once('\n').context("No font found")?;
    // The upper bits are for the style of a variable font.
    let index = index.parse::<u32>().unwrap_or(0) & 0xffff;
    let opened = File::open(file).with_context(|| format!("Couldn't read {file}"))?;
    // SAFETY: font files don't change while they are used, updates replace them.
    let data = unsafe { memmap2::Mmap::map(&opened)? };
    // Fonts are used until the program ends.
    let data: &'static memmap2::Mmap = Box::leak(Box::new(data));
    FontRef::try_from_slice_and_index(data, index)
        .with_context(|| format!("Couldn't use the font {file}"))
}
