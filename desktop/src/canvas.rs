// SPDX-License-Identifier: GPL-3.0-only

//! Draws shapes, text and pictures.
//!
//! All positions are in pixels as the settings use them. On a screen with small
//! pixels, `scale` is how many real ones each of them has.

use std::{collections::HashMap, fs::File, process::Command};

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use anyhow::{Context, Result};
use tiny_skia::{
    ColorU8, FillRule, FilterQuality, Paint, PathBuilder, Pixmap, PixmapPaint, PixmapRef, Stroke,
    Transform,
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

    /// A copy of a part, to draw on it without touching the rest.
    pub fn cut(&self, area: Rect) -> Canvas {
        let mut part = Canvas::new(area, self.scale);
        let (x, y) = self.place(area.x, area.y);
        copy(&self.image, (x, y), &mut part.image, (0, 0));
        part
    }

    /// Puts a part back that came from `cut`.
    pub fn put(&mut self, part: &Canvas) {
        let place = self.place(part.origin.0, part.origin.1);
        copy(&part.image, (0, 0), &mut self.image, place);
    }

    /// The pixel at a position.
    fn place(&self, x: f32, y: f32) -> (i32, i32) {
        let place = |value: f32, origin: f32| ((value - origin) * self.scale).round() as i32;
        (place(x, self.origin.0), place(y, self.origin.1))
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
        // The middle of a large area has no round corners. Filling it row by
        // row is much faster than drawing a shape.
        let radius = radius.min(area.w / 2.0).min(area.h / 2.0).max(0.0);
        if color[3] == 255 && area.w >= 64.0 && area.h - 2.0 * radius >= 16.0 && self.fits(area) {
            let end = (radius * self.scale).ceil() / self.scale;
            self.fill_rows(
                Rect::new(area.x, area.y + end, area.w, area.h - 2.0 * end),
                color,
            );
            if end > 0.0 {
                let top = Rect { h: end, ..area };
                let bottom = Rect::new(area.x, area.bottom() - end, area.w, end);
                self.fill_shape(top, [radius, 0.0], color);
                self.fill_shape(bottom, [0.0, radius], color);
            }
            return;
        }
        self.fill_shape(area, [radius; 2], color);
    }

    fn fill_shape(&mut self, area: Rect, corners: [f32; 2], color: Color) {
        if !self.is_visible(area) {
            return;
        }
        if let Some(path) = rounded(area, corners) {
            let transform = self.transform();
            self.image
                .fill_path(&path, &paint(color), FillRule::Winding, transform, None);
        }
    }

    /// Whether the edges are exactly between two pixels.
    fn fits(&self, area: Rect) -> bool {
        let exact = |value: f32, origin: f32| {
            let pixels = (value - origin) * self.scale;
            (pixels - pixels.round()).abs() < 0.01
        };
        exact(area.x, self.origin.0)
            && exact(area.right(), self.origin.0)
            && exact(area.y, self.origin.1)
            && exact(area.bottom(), self.origin.1)
    }

    fn fill_rows(&mut self, area: Rect, [red, green, blue, _]: Color) {
        let (width, height) = (self.image.width() as i32, self.image.height() as i32);
        let (left, top) = self.place(area.x, area.y);
        let (right, bottom) = self.place(area.right(), area.bottom());
        let [left, right] = [left, right].map(|x| x.clamp(0, width) as usize);
        let color = ColorU8::from_rgba(red, green, blue, 255).premultiply();
        let pixels = self.image.pixels_mut();
        for y in top.clamp(0, height)..bottom.clamp(0, height) {
            let row = y as usize * width as usize;
            pixels[row + left..row + right].fill(color);
        }
    }

    /// A line of one pixel along the inside of the edge.
    pub fn outline(&mut self, area: Rect, radius: f32, width: f32, color: Color) {
        if !self.is_visible(area) {
            return;
        }
        let half = width / 2.0;
        if let Some(path) = rounded(area.inset(half), [(radius - half).max(0.0); 2]) {
            let stroke = Stroke {
                width,
                ..Default::default()
            };
            let transform = self.transform();
            self.image
                .stroke_path(&path, &paint(color), &stroke, transform, None);
        }
    }

    /// A line from point to point.
    pub fn stroke(&mut self, points: &[(f32, f32)], width: f32, color: Color) {
        if let Some(path) = polygon(points, false) {
            let stroke = Stroke {
                width,
                line_cap: tiny_skia::LineCap::Round,
                line_join: tiny_skia::LineJoin::Round,
                ..Default::default()
            };
            let transform = self.transform();
            self.image
                .stroke_path(&path, &paint(color), &stroke, transform, None);
        }
    }

    /// Fills everything between these points.
    pub fn shape(&mut self, points: &[(f32, f32)], color: Color) {
        if let Some(path) = polygon(points, true) {
            let transform = self.transform();
            self.image
                .fill_path(&path, &paint(color), FillRule::Winding, transform, None);
        }
    }

    /// Draws a picture as large as `area`.
    pub fn photo(&mut self, area: Rect, picture: PixmapRef) {
        if !self.is_visible(area) {
            return;
        }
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

    /// Copies `area` from the same place of a picture that is as large as this.
    pub fn uncover(&mut self, area: Rect, picture: &Pixmap) {
        let area = area.overlap(&self.area());
        let (left, top) = self.place(area.x, area.y);
        let (right, bottom) = self.place(area.right(), area.bottom());
        let row = self.image.width() as usize;
        if right <= left || picture.width() != self.image.width() {
            return;
        }
        for y in top.max(0) as usize..(bottom as u32).min(picture.height()) as usize {
            let part = y * row + left as usize..y * row + right as usize;
            self.image.pixels_mut()[part.clone()].copy_from_slice(&picture.pixels()[part]);
        }
    }

    /// Draws a picture that has the right size for this screen already.
    pub fn picture(&mut self, x: f32, y: f32, picture: PixmapRef) {
        let (x, y) = self.place(x, y);
        self.image.draw_pixmap(
            x,
            y,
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

fn polygon(points: &[(f32, f32)], close: bool) -> Option<tiny_skia::Path> {
    let (first, rest) = points.split_first()?;
    let mut path = PathBuilder::new();
    path.move_to(first.0, first.1);
    for (x, y) in rest {
        path.line_to(*x, *y);
    }
    if close {
        path.close();
    }
    path.finish()
}

/// Copies as much of a picture as fits into another one. `from` and `to` are the
/// positions of the same pixel in both.
fn copy(source: &Pixmap, from: (i32, i32), target: &mut Pixmap, to: (i32, i32)) {
    let size = |picture: &Pixmap| (picture.width() as i32, picture.height() as i32);
    let ((from_w, from_h), (to_w, to_h)) = (size(source), size(target));
    // Nothing is copied from or to a place outside of a picture.
    let (skip_x, skip_y) = ((-from.0.min(to.0)).max(0), (-from.1.min(to.1)).max(0));
    let (from, to) = (
        (from.0 + skip_x, from.1 + skip_y),
        (to.0 + skip_x, to.1 + skip_y),
    );
    let width = (from_w - from.0).min(to_w - to.0);
    let height = (from_h - from.1).min(to_h - to.1);
    if width <= 0 {
        return;
    }
    for y in 0..height {
        let start = |row_width: i32, (x, top): (i32, i32)| ((top + y) * row_width + x) as usize;
        let (from, to) = (start(from_w, from), start(to_w, to));
        let row = &source.pixels()[from..from + width as usize];
        target.pixels_mut()[to..to + width as usize].copy_from_slice(row);
    }
}

/// `corners` are how round the upper and the lower ones are.
fn rounded(area: Rect, corners: [f32; 2]) -> Option<tiny_skia::Path> {
    let Rect { x, y, w, h } = area;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    // Both share the height, unless only one end is round.
    let most = if corners.contains(&0.0) { h } else { h / 2.0 };
    let [r, s] = corners.map(|radius| radius.min(w / 2.0).min(most));
    let mut path = PathBuilder::new();
    if r <= 0.0 && s <= 0.0 {
        path.push_rect(tiny_skia::Rect::from_xywh(x, y, w, h)?);
        return path.finish();
    }
    let (right, bottom) = (x + w, y + h);
    // How far the control points of a curve are from the corner of a circle.
    let [k, l] = [r, s].map(|radius| radius * 0.4477);
    path.move_to(x + r, y);
    path.line_to(right - r, y);
    path.cubic_to(right - k, y, right, y + k, right, y + r);
    path.line_to(right, bottom - s);
    path.cubic_to(right, bottom - l, right - l, bottom, right - s, bottom);
    path.line_to(x + s, bottom);
    path.cubic_to(x + l, bottom, x, bottom - l, x, bottom - s);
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

    /// Large areas are filled in another way, which has to look the same.
    #[test]
    fn large_areas() {
        let color = [200, 100, 50, 255];
        for (scale, radius) in [(1.0, 0.0), (1.0, 8.0), (2.0, 8.0), (1.5, 6.0), (1.0, 300.0)] {
            let whole = Rect::new(0.0, 0.0, 120.0, 100.0);
            for area in [
                Rect::new(10.0, 10.0, 80.0, 60.0),
                Rect::new(-10.0, -20.0, 100.0, 200.0),
            ] {
                let mut fast = Canvas::new(whole, scale);
                fast.fill(area, radius, color);
                let mut slow = Canvas::new(whole, scale);
                slow.fill_shape(area, [radius; 2], color);
                for (a, b) in fast.image.data().iter().zip(slow.image.data()) {
                    assert!(a.abs_diff(*b) <= 3, "{scale} {radius} {area:?}: {a} {b}");
                }
            }
        }
    }

    #[test]
    fn parts() {
        let mut canvas = Canvas::new(Rect::new(0.0, 0.0, 20.0, 20.0), 1.0);
        let (red, blue) = ([255, 0, 0, 255], [0, 0, 255, 255]);
        canvas.fill(canvas.area(), 0.0, red);
        let pixel = |canvas: &Canvas, x: u32, y: u32| {
            let color = canvas.image.pixel(x, y).unwrap();
            (color.red(), color.blue())
        };
        // Partly outside.
        let mut part = canvas.cut(Rect::new(10.0, 15.0, 20.0, 20.0));
        assert_eq!(pixel(&part, 0, 0), (255, 0));
        part.fill(Rect::new(12.0, 0.0, 30.0, 30.0), 0.0, blue);
        canvas.put(&part);
        assert_eq!(pixel(&canvas, 11, 16), (255, 0));
        assert_eq!(pixel(&canvas, 12, 16), (0, 255));
        assert_eq!(pixel(&canvas, 12, 14), (255, 0));
        // Completely outside.
        let part = canvas.cut(Rect::new(-50.0, -50.0, 20.0, 20.0));
        canvas.put(&part);
        assert_eq!(pixel(&canvas, 0, 0), (255, 0));
    }
}
