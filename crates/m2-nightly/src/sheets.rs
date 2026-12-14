//! Contact sheets of a run's recorded frames, for the triage to scan for
//! what the logs can't show (a rider on a roof, a hole in the sky).
//!
//! Each run records a frame of play every second (`m2-alpha --record
//! 0,<seconds>,1`, numbered PPMs in `<id>-rec/`). They are shrunk to a
//! quarter and laid out [`COLUMNS`] by [`ROWS`], a minute to a sheet, each
//! tile stamped with its time of play (`m:ss`), and written as
//! `<id>-sheet-NNN.png`; the frames are then deleted.
//!
//! Provenance: tooling only (invented); nothing here is a game rule.

use std::path::Path;

use anyhow::Context;

/// Frames recorded a second.
pub const FPS: u32 = 1;
/// Tiles across and down a sheet: a minute of play at [`FPS`].
pub const COLUMNS: usize = 10;
pub const ROWS: usize = 6;
/// Frames are shrunk by this much each way.
pub const SHRINK: usize = 4;
/// Dark lines between tiles (pixels).
const GAP: usize = 2;

/// An RGB picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    /// Rows top to bottom, three bytes a pixel.
    pub rgb: Vec<u8>,
}

impl Picture {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            rgb: vec![0; width * height * 3],
        }
    }

    fn set(&mut self, x: usize, y: usize, c: [u8; 3]) {
        if x < self.width && y < self.height {
            let i = (y * self.width + x) * 3;
            self.rgb[i..i + 3].copy_from_slice(&c);
        }
    }

    /// A binary PPM (`P6`, maximum 255), as `m2-alpha` writes them.
    pub fn from_ppm(bytes: &[u8]) -> anyhow::Result<Self> {
        let mut fields = Vec::new();
        let mut at = 0;
        while fields.len() < 4 {
            while at < bytes.len() && bytes[at].is_ascii_whitespace() {
                at += 1;
            }
            if bytes.get(at) == Some(&b'#') {
                while at < bytes.len() && bytes[at] != b'\n' {
                    at += 1;
                }
                continue;
            }
            let start = at;
            while at < bytes.len() && !bytes[at].is_ascii_whitespace() {
                at += 1;
            }
            anyhow::ensure!(at > start, "PPM header cut short");
            fields.push(std::str::from_utf8(&bytes[start..at])?.to_owned());
        }
        anyhow::ensure!(fields[0] == "P6", "not a binary PPM");
        let width: usize = fields[1].parse()?;
        let height: usize = fields[2].parse()?;
        anyhow::ensure!(fields[3] == "255", "PPM maximum is not 255");
        let data = bytes.get(at + 1..).unwrap_or_default();
        anyhow::ensure!(data.len() >= width * height * 3, "PPM pixels cut short");
        Ok(Self {
            width,
            height,
            rgb: data[..width * height * 3].to_vec(),
        })
    }

    /// Shrunk `by` times each way, each pixel the mean of its block.
    pub fn shrink(&self, by: usize) -> Self {
        let by = by.max(1);
        let (w, h) = (self.width / by, self.height / by);
        let mut out = Self::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let mut sum = [0u32; 3];
                for dy in 0..by {
                    for dx in 0..by {
                        let i = ((y * by + dy) * self.width + x * by + dx) * 3;
                        for (s, &v) in sum.iter_mut().zip(&self.rgb[i..i + 3]) {
                            *s += u32::from(v);
                        }
                    }
                }
                let n = (by * by) as u32;
                out.set(x, y, sum.map(|s| (s / n) as u8));
            }
        }
        out
    }

    /// Puts `p` with its top left at (`x`, `y`).
    fn paste(&mut self, p: &Picture, x: usize, y: usize) {
        for row in 0..p.height {
            for col in 0..p.width {
                let i = (row * p.width + col) * 3;
                self.set(x + col, y + row, [p.rgb[i], p.rgb[i + 1], p.rgb[i + 2]]);
            }
        }
    }

    /// Writes `text` (digits and `:`) at (`x`, `y`), white on a black box,
    /// each font pixel `scale` pixels.
    pub fn stamp(&mut self, text: &str, x: usize, y: usize, scale: usize) {
        let w = text.chars().count() * 4 * scale + scale;
        for yy in y..y + 7 * scale {
            for xx in x..x + w {
                self.set(xx, yy, [0, 0, 0]);
            }
        }
        for (k, ch) in text.chars().enumerate() {
            let Some(glyph) = glyph(ch) else { continue };
            for (row, bits) in glyph.iter().enumerate() {
                for col in 0..3 {
                    if bits & (0b100 >> col) != 0 {
                        for sy in 0..scale {
                            for sx in 0..scale {
                                self.set(
                                    x + scale + (k * 4 + col) * scale + sx,
                                    y + scale + row * scale + sy,
                                    [255, 255, 255],
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    pub fn write_png(&self, path: &Path) -> anyhow::Result<()> {
        let file = std::fs::File::create(path).with_context(|| path.display().to_string())?;
        let mut enc = png::Encoder::new(
            std::io::BufWriter::new(file),
            self.width as u32,
            self.height as u32,
        );
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(&self.rgb)?;
        Ok(())
    }
}

/// A 3x5 digit (or colon), rows top to bottom, bit 2 the left column.
fn glyph(c: char) -> Option<[u8; 5]> {
    Some(match c {
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b001, 0b001, 0b001],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        ':' => [0b000, 0b010, 0b000, 0b010, 0b000],
        _ => return None,
    })
}

/// `seconds` of play as `m:ss`.
pub fn clock(seconds: u32) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// Lays `frames` (tile-sized, frame `k` at `first + k` seconds) out as one
/// sheet, each stamped with its time.
pub fn sheet(frames: &[Picture], first: u32) -> Picture {
    let (tw, th) = frames.first().map_or((0, 0), |f| (f.width, f.height));
    let mut out = Picture::new(
        COLUMNS * tw + (COLUMNS + 1) * GAP,
        ROWS * th + (ROWS + 1) * GAP,
    );
    out.rgb.fill(24);
    for (k, f) in frames.iter().enumerate().take(COLUMNS * ROWS) {
        let (x, y) = (
            GAP + (k % COLUMNS) * (tw + GAP),
            GAP + (k / COLUMNS) * (th + GAP),
        );
        out.paste(f, x, y);
        out.stamp(&clock(first + (k as u32) / FPS), x, y, 2);
    }
    out
}

/// Makes the contact sheets of the frames in `rec` (`000000.ppm`...)
/// as `<out>/<id>-sheet-NNN.png`; returns how many. Frames that can't be
/// read are left out.
pub fn make(rec: &Path, out: &Path, id: &str) -> anyhow::Result<usize> {
    let mut names: Vec<_> = std::fs::read_dir(rec)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "ppm"))
        .collect();
    names.sort();
    let per = COLUMNS * ROWS;
    let mut made = 0;
    for (n, chunk) in names.chunks(per).enumerate() {
        let frames: Vec<Picture> = chunk
            .iter()
            .filter_map(|p| std::fs::read(p).ok())
            .filter_map(|b| Picture::from_ppm(&b).ok())
            .map(|p| p.shrink(SHRINK))
            .collect();
        if frames.is_empty() {
            continue;
        }
        let first = (n * per) as u32 / FPS;
        sheet(&frames, first).write_png(&out.join(format!("{id}-sheet-{n:03}.png")))?;
        made += 1;
    }
    Ok(made)
}
