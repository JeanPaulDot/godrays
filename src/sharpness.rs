//! The sharpness test: how close the streamed picture is to the original.
//!
//! A test card fills the left half of the screen: a frame counter, a still
//! band (small text, coloured text, one-pixel lines, the details of a game's
//! HUD) and a band that scrolls a few pixels every frame (the motion of a
//! game's camera). The view-only client sits on the right half, borderless
//! and at the stream's exact size, so its left half shows the streamed card
//! pixel for pixel. In each screenshot the streamed card's counter says
//! which card it was; that card is drawn again from its number and compared.
//! The difference is the error the stream added: mean squared error, given
//! as PSNR in dB, where +6 dB is four times less error.

use crate::beacon::Frame;

/// Pixels the moving band scrolls per card frame.
pub const SPEED: usize = 6;
/// Height of the frame-counter band at the top.
const BAR_H: usize = 96;
/// Height of the still band below it.
const STILL_H: usize = 256;
/// Height of the moving texture before it repeats.
const PERIOD: usize = 1024;
const TILE: usize = 64;
/// Rows left out at the bottom of the card: the taskbar can cover them.
const BOTTOM: usize = 80;
/// Columns left out on each side.
const SIDE: usize = 8;

/// Text colour on background colour pairs: the colour edges that 4:2:0
/// chroma blurs.
const COLOURS: [([u8; 3], [u8; 3]); 4] = [
    ([255, 48, 48], [24, 48, 210]),
    ([60, 240, 110], [170, 20, 160]),
    ([255, 220, 30], [20, 90, 240]),
    ([250, 250, 250], [220, 30, 30]),
];

pub struct Card {
    pub width: usize,
    pub height: usize,
    still: Vec<[u8; 3]>,
    moving: Vec<[u8; 3]>,
}

impl Card {
    /// A card `width` x `height` pixels. Needs at least 320 x 480.
    pub fn new(width: usize, height: usize) -> Self {
        let width = width.max(320);
        let height = height.max(BAR_H + STILL_H + BOTTOM + 48);
        let still = (0..STILL_H)
            .flat_map(|y| (0..width).map(move |x| pattern(x, y, 0x51)))
            .collect();
        let moving = (0..PERIOD)
            .flat_map(|y| (0..width).map(move |x| pattern(x, y, 0x7A)))
            .collect();
        Self {
            width,
            height,
            still,
            moving,
        }
    }

    /// The card's pixel at (`x`, `y`) on frame `n`.
    pub fn pixel(&self, n: u16, x: usize, y: usize) -> [u8; 3] {
        if y < BAR_H {
            return bar_pixel(self.width, n, x, y);
        }
        if y < BAR_H + STILL_H {
            return self.still[(y - BAR_H) * self.width + x];
        }
        let offset = (n as usize * SPEED) % PERIOD;
        let row = (y - BAR_H - STILL_H + offset) % PERIOD;
        self.moving[row * self.width + x]
    }

    /// Frame `n` as RGBA rows, for a texture.
    pub fn rgba(&self, n: u16) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.width * self.height * 4);
        for y in 0..self.height {
            for x in 0..self.width {
                let [r, g, b] = self.pixel(n, x, y);
                out.extend_from_slice(&[r, g, b, 255]);
            }
        }
        out
    }
}

// ---------------------------------------------------------------- counter

/// The counter cell under (`x`, `y`): bit index and whether it is the check
/// row (which shows every bit inverted).
fn bar_cell(width: usize, x: usize, y: usize) -> Option<(usize, bool)> {
    let pitch = (width - 32) / 16;
    let cell_w = pitch - 8;
    if x < 16 || (x - 16) / pitch >= 16 || (x - 16) % pitch >= cell_w {
        return None;
    }
    let check = match y {
        8..=43 => false,
        52..=87 => true,
        _ => return None,
    };
    Some(((x - 16) / pitch, check))
}

fn bar_pixel(width: usize, n: u16, x: usize, y: usize) -> [u8; 3] {
    match bar_cell(width, x, y) {
        Some((bit, check)) => {
            let on = (n >> (15 - bit)) & 1 == 1;
            if on != check {
                [255; 3]
            } else {
                [0; 3]
            }
        }
        None => [16, 16, 16],
    }
}

fn luma(frame: &Frame, x: usize, y: usize) -> f32 {
    let i = (y * frame.width + x) * 4;
    let p = &frame.bgra[i..i + 3];
    0.114 * p[0] as f32 + 0.587 * p[1] as f32 + 0.299 * p[2] as f32
}

/// The frame number of the card whose top-left is at (`x0`, `y0`) in
/// `frame`, if its counter reads cleanly.
pub fn read_counter(frame: &Frame, width: usize, x0: usize, y0: usize) -> Option<u16> {
    let pitch = (width - 32) / 16;
    let cell_w = pitch - 8;
    if x0 + width > frame.width || y0 + BAR_H > frame.height {
        return None;
    }
    let mean = |bit: usize, top: usize| {
        let left = x0 + 16 + bit * pitch + cell_w / 4;
        let mut sum = 0.0;
        let mut count = 0.0;
        for y in y0 + top + 9..y0 + top + 27 {
            for x in left..left + cell_w / 2 {
                sum += luma(frame, x, y);
                count += 1.0;
            }
        }
        sum / count
    };
    let mut value = 0u16;
    for bit in 0..16 {
        let (a, b) = (mean(bit, 8), mean(bit, 52));
        // Clear black and white only, and opposite in the check row: a
        // frame torn mid-change is rejected rather than misread.
        let clear = |v: f32| !(70.0..=185.0).contains(&v);
        if !clear(a) || !clear(b) || (a > 128.0) == (b > 128.0) {
            return None;
        }
        if a > 128.0 {
            value |= 1 << (15 - bit);
        }
    }
    Some(value)
}

// ---------------------------------------------------------------- scoring

/// Mean squared error per colour channel, in the still and moving bands.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    pub still: f64,
    pub moving: f64,
}

impl Sample {
    pub fn total(&self) -> f64 {
        (self.still * STILL_H as f64 + self.moving * 3.0 * STILL_H as f64) / (4.0 * STILL_H as f64)
    }
}

/// PSNR in dB for a mean squared error on 8-bit values.
pub fn psnr(mse: f64) -> f64 {
    if mse <= 1e-9 {
        99.0
    } else {
        10.0 * (255.0f64 * 255.0 / mse).log10()
    }
}

fn mse_rows(
    card: &Card,
    frame: &Frame,
    n: u16,
    x0: usize,
    y0: usize,
    rows: std::ops::Range<usize>,
    step: usize,
) -> f64 {
    let mut sum = 0.0f64;
    let mut count = 0usize;
    for y in rows.step_by(step) {
        let line = (y0 + y) * frame.width;
        for x in (SIDE..card.width - SIDE).step_by(step) {
            let expected = card.pixel(n, x, y);
            let i = (line + x0 + x) * 4;
            let got = [frame.bgra[i + 2], frame.bgra[i + 1], frame.bgra[i]];
            for c in 0..3 {
                let d = expected[c] as f64 - got[c] as f64;
                sum += d * d;
            }
            count += 3;
        }
    }
    sum / count.max(1) as f64
}

fn moving_rows(card: &Card) -> std::ops::Range<usize> {
    BAR_H + STILL_H..card.height.saturating_sub(BOTTOM).max(BAR_H + STILL_H + 1)
}

/// The error of the card shown at (`x0`, `y0`) in `frame`, against the card
/// its counter names. `step` > 1 samples every `step`-th pixel.
pub fn measure(card: &Card, frame: &Frame, x0: usize, y0: usize, step: usize) -> Option<Sample> {
    if x0 + card.width > frame.width || y0 + card.height > frame.height {
        return None;
    }
    let n = read_counter(frame, card.width, x0, y0)?;
    Some(Sample {
        still: mse_rows(card, frame, n, x0, y0, BAR_H..BAR_H + STILL_H, step),
        moving: mse_rows(card, frame, n, x0, y0, moving_rows(card), step),
    })
}

/// Finds where the streamed card really is, within `reach` pixels of
/// (`x0`, `y0`): the client may draw its picture a pixel or two off.
pub fn locate(
    card: &Card,
    frame: &Frame,
    x0: usize,
    y0: usize,
    reach: usize,
) -> Option<(usize, usize)> {
    let mut best: Option<(f64, usize, usize)> = None;
    for y in y0.saturating_sub(reach)..=y0 + reach {
        for x in x0.saturating_sub(reach)..=x0 + reach {
            if x + card.width > frame.width || y + card.height > frame.height {
                continue;
            }
            // The still band does not depend on the frame number.
            let mse = mse_rows(card, frame, 0, x, y, BAR_H..BAR_H + STILL_H, 3);
            if best.is_none_or(|(b, _, _)| mse < b) {
                best = Some((mse, x, y));
            }
        }
    }
    best.map(|(_, x, y)| (x, y))
}

// --------------------------------------------------------------- patterns

fn hash(mut v: u32) -> u32 {
    v ^= v >> 16;
    v = v.wrapping_mul(0x7feb_352d);
    v ^= v >> 15;
    v = v.wrapping_mul(0x846c_a68b);
    v ^ (v >> 16)
}

fn h3(a: usize, b: usize, c: u32) -> u32 {
    hash(a as u32 ^ hash(b as u32 ^ hash(c)))
}

/// The test texture at (`x`, `y`): 64-pixel tiles of six kinds.
fn pattern(x: usize, y: usize, seed: u32) -> [u8; 3] {
    let (lx, ly) = (x % TILE, y % TILE);
    let tile = h3(x / TILE, y / TILE, seed);
    match tile % 6 {
        0 => text(x, y, tile, [235, 235, 235], [18, 18, 22]),
        1 => {
            let (fg, bg) = COLOURS[(tile >> 8) as usize % COLOURS.len()];
            text(x, y, tile, fg, bg)
        }
        2 => lines(lx, ly, tile),
        3 => zone_plate(lx, ly),
        4 => natural(x, y, seed),
        _ => gradient(x, y, lx, ly, seed),
    }
}

/// Rows of 5 x 7 glyphs on a 6 x 10 grid, about as dense as small UI text.
fn text(x: usize, y: usize, tile: u32, fg: [u8; 3], bg: [u8; 3]) -> [u8; 3] {
    let (gx, gy) = (x % 6, y % 10);
    if gx >= 5 || gy >= 7 {
        return bg;
    }
    let glyph = h3(x / 6, y / 10, tile);
    if glyph.is_multiple_of(6) {
        return bg; // a space between words
    }
    let bit = gy * 5 + gx;
    let a = (glyph as u64) | ((hash(glyph) as u64) << 32);
    let b = hash(glyph ^ 0x9e37_79b9) as u64 | ((hash(glyph ^ 0x85eb_ca6b) as u64) << 32);
    if (a & b) >> bit & 1 == 1 {
        fg
    } else {
        bg
    }
}

/// One-pixel line pairs and checkerboards.
fn lines(lx: usize, ly: usize, tile: u32) -> [u8; 3] {
    let on = match (tile >> 4) % 5 {
        0 => lx.is_multiple_of(2),
        1 => ly.is_multiple_of(2),
        2 => (lx + ly).is_multiple_of(2),
        3 => (lx + ly) % 4 < 2,
        _ => lx.is_multiple_of(3),
    };
    if on {
        [240; 3]
    } else {
        [12; 3]
    }
}

/// Rings whose frequency rises to the pixel limit at the tile's edge.
fn zone_plate(lx: usize, ly: usize) -> [u8; 3] {
    let (dx, dy) = (lx as f32 - 31.5, ly as f32 - 31.5);
    let v = 0.5 + 0.5 * (std::f32::consts::PI * (dx * dx + dy * dy) / 64.0).cos();
    [(v * 255.0) as u8; 3]
}

/// Smooth colour noise with fine grain: the look of a rendered scene.
fn natural(x: usize, y: usize, seed: u32) -> [u8; 3] {
    const CELL: usize = 16;
    let (xi, yi) = (x / CELL, y / CELL);
    let wrap = PERIOD / CELL;
    let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
    let fx = smooth((x % CELL) as f32 / CELL as f32);
    let fy = smooth((y % CELL) as f32 / CELL as f32);
    let corner = |cx: usize, cy: usize, c: u32| (h3(cx, cy % wrap, seed + 9 + c) & 0xFF) as f32;
    let grain = (h3(x, y, seed + 3) % 25) as f32 - 12.0;
    let mut out = [0u8; 3];
    for (c, value) in out.iter_mut().enumerate() {
        let c = c as u32;
        let top = corner(xi, yi, c) * (1.0 - fx) + corner(xi + 1, yi, c) * fx;
        let bottom = corner(xi, yi + 1, c) * (1.0 - fx) + corner(xi + 1, yi + 1, c) * fx;
        *value = (top * (1.0 - fy) + bottom * fy + grain).clamp(0.0, 255.0) as u8;
    }
    out
}

/// Colour ramps with a little grain: banding shows here.
fn gradient(x: usize, y: usize, lx: usize, ly: usize, seed: u32) -> [u8; 3] {
    let grain = (h3(x, y, seed + 5) % 9) as i32 - 4;
    let ramp = |v: i32| (v + grain).clamp(0, 255) as u8;
    [
        ramp(lx as i32 * 4),
        ramp(ly as i32 * 4),
        ramp(255 - lx as i32 * 2 - ly as i32 * 2),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame_of(card: &Card, n: u16, x0: usize, y0: usize, w: usize, h: usize) -> Frame {
        let mut bgra = vec![0u8; w * h * 4];
        for y in 0..card.height {
            for x in 0..card.width {
                let [r, g, b] = card.pixel(n, x, y);
                let i = ((y0 + y) * w + x0 + x) * 4;
                bgra[i..i + 4].copy_from_slice(&[b, g, r, 255]);
            }
        }
        Frame {
            width: w,
            height: h,
            bgra,
        }
    }

    #[test]
    fn counter_round_trips_and_a_perfect_copy_scores_zero() {
        let card = Card::new(480, 540);
        for n in [0u16, 1, 777, 40_000, 65_535] {
            let frame = frame_of(&card, n, 3, 2, 500, 560);
            assert_eq!(read_counter(&frame, card.width, 3, 2), Some(n));
            let sample = measure(&card, &frame, 3, 2, 1).unwrap();
            assert_eq!(sample, Sample::default());
            assert_eq!(locate(&card, &frame, 4, 1, 2), Some((3, 2)));
        }
    }

    #[test]
    fn the_moving_band_scrolls_and_error_is_counted() {
        let card = Card::new(480, 540);
        let frame = frame_of(&card, 10, 0, 0, 480, 540);
        // Read as frame 10 it is perfect; the still band matches any frame.
        let mut wrong = frame_of(&card, 11, 0, 0, 480, 540);
        // Keep the counter of frame 10 so the moving band is compared
        // against the wrong frame.
        wrong.bgra[..480 * BAR_H * 4].copy_from_slice(&frame.bgra[..480 * BAR_H * 4]);
        let sample = measure(&card, &wrong, 0, 0, 1).unwrap();
        assert_eq!(sample.still, 0.0);
        assert!(sample.moving > 100.0, "{sample:?}");
        assert!((psnr(sample.moving) - psnr(sample.moving / 4.0) + 6.02).abs() < 0.01);
    }
}
