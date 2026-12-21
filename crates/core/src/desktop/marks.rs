//! Element numbers drawn on a desktop screenshot: a pink outline around each
//! element and its number in a small pink tag (a built-in 3×5 digit font,
//! so no font file is needed).

use image::{Rgba, RgbaImage};

use super::Rect;

const PINK: Rgba<u8> = Rgba([255, 45, 149, 255]);
const WHITE: Rgba<u8> = Rgba([255, 255, 255, 255]);

/// 3×5 digits, one row per `u8` (bit 2 = left column).
const DIGITS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b001, 0b001, 0b001],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];

/// Pixels per font cell.
const SCALE: i32 = 2;

fn put(img: &mut RgbaImage, x: i32, y: i32, c: Rgba<u8>) {
    if x >= 0 && y >= 0 && (x as u32) < img.width() && (y as u32) < img.height() {
        img.put_pixel(x as u32, y as u32, c);
    }
}

fn fill(img: &mut RgbaImage, r: Rect, c: Rgba<u8>) {
    for y in r.y..r.y + r.h {
        for x in r.x..r.x + r.w {
            put(img, x, y, c);
        }
    }
}

/// An outline `t` pixels thick.
pub fn outline(img: &mut RgbaImage, r: Rect, t: i32) {
    fill(img, Rect { h: t, ..r }, PINK);
    fill(
        img,
        Rect {
            y: r.y + r.h - t,
            h: t,
            ..r
        },
        PINK,
    );
    fill(img, Rect { w: t, ..r }, PINK);
    fill(
        img,
        Rect {
            x: r.x + r.w - t,
            w: t,
            ..r
        },
        PINK,
    );
}

/// Width of the tag for `n`.
fn tag_width(n: u64) -> i32 {
    let digits = n.to_string().len() as i32;
    digits * 4 * SCALE - SCALE + 4
}

/// The number `n` in a tag whose top-left corner is at (x, y).
pub fn tag(img: &mut RgbaImage, x: i32, y: i32, n: u64) {
    let w = tag_width(n);
    let h = 5 * SCALE + 4;
    // Keep the tag inside the picture.
    let x = x.clamp(0, (img.width() as i32 - w).max(0));
    let y = y.clamp(0, (img.height() as i32 - h).max(0));
    fill(img, Rect { x, y, w, h }, PINK);
    let mut cx = x + 2;
    for ch in n.to_string().bytes() {
        let glyph = DIGITS[(ch - b'0') as usize];
        for (row, bits) in glyph.iter().enumerate() {
            for col in 0..3 {
                if bits & (0b100 >> col) != 0 {
                    fill(
                        img,
                        Rect {
                            x: cx + col * SCALE,
                            y: y + 2 + row as i32 * SCALE,
                            w: SCALE,
                            h: SCALE,
                        },
                        WHITE,
                    );
                }
            }
        }
        cx += 4 * SCALE;
    }
}

/// Outline each element and tag it with its number (1-based, in order).
/// `rects` are in picture pixels.
pub fn draw(img: &mut RgbaImage, rects: &[(u64, Rect)]) {
    for (_, r) in rects {
        outline(img, *r, 2);
    }
    // Tags after outlines, so a neighbour's outline never covers a number.
    for (n, r) in rects {
        tag(img, r.x, r.y - (5 * SCALE + 4) / 2, *n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_inside_the_picture() {
        let mut img = RgbaImage::new(40, 30);
        draw(
            &mut img,
            &[(
                12,
                Rect {
                    x: 30,
                    y: 25,
                    w: 30,
                    h: 30,
                },
            )],
        );
        // Tag clamped to the bottom-right corner; outline clipped.
        assert_eq!(*img.get_pixel(39, 29), PINK);
        assert!(img.pixels().any(|p| *p == WHITE));
    }
}
