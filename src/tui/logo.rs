use anyhow::{Context, Result};
use image::RgbaImage;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

pub fn load() -> Result<RgbaImage> {
    let image = image::load_from_memory(include_bytes!("../../assets/ramster.png"))
        .context("cannot decode assets/ramster.png")?
        .into_rgba8();
    Ok(image)
}

pub fn draw(buf: &mut Buffer, area: Rect, image: &RgbaImage) {
    let (source_width, source_height) = image.dimensions();
    if area.width == 0 || area.height == 0 || source_width == 0 || source_height == 0 {
        return;
    }
    let side = (area.width as u32).min(area.height as u32 * 2);
    if side < 2 {
        return;
    }
    let columns = side;
    let rows = side.div_ceil(2);
    if rows > area.height as u32 {
        return;
    }
    let left = area.x + (area.width - columns as u16) / 2;
    let top = area.y + (area.height - rows as u16) / 2;

    for row in 0..rows {
        for column in 0..columns {
            let x = (column * source_width / columns).min(source_width - 1);
            let upper_y = (row * 2 * source_height / (rows * 2)).min(source_height - 1);
            let lower_y = ((row * 2 + 1) * source_height / (rows * 2)).min(source_height - 1);
            let upper = image.get_pixel(x, upper_y).0;
            let lower = image.get_pixel(x, lower_y).0;
            let cell = buf.get_mut(left + column as u16, top + row as u16);
            cell.set_symbol("▀").set_fg(rgb(upper)).set_bg(rgb(lower));
        }
    }
}

fn rgb(pixel: [u8; 4]) -> Color {
    Color::Rgb(pixel[0], pixel[1], pixel[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_svg_render_decodes() {
        let image = load().unwrap();
        assert_eq!(image.dimensions(), (256, 256));
        assert_eq!(image.as_raw().len(), 256 * 256 * 4);
    }

    #[test]
    fn draw_handles_tiny_and_empty_areas() {
        let image = load().unwrap();
        let mut tiny = Buffer::empty(Rect::new(0, 0, 1, 1));
        draw(&mut tiny, Rect::new(0, 0, 1, 1), &image);
        let mut empty = Buffer::empty(Rect::new(0, 0, 0, 0));
        draw(&mut empty, Rect::new(0, 0, 0, 0), &image);
    }

    #[test]
    fn pixel_colors_keep_alpha_ignored() {
        assert_eq!(rgb([1, 2, 3, 0]), Color::Rgb(1, 2, 3));
    }
}
