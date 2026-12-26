use crate::card::{BarcodeType, Card};
use image::{GrayImage, Luma};
use rxing::{MultiFormatReader, MultiFormatWriter, Reader, Writer};
use std::path::{Path, PathBuf};

/// A reduced quiet-zone margin (MARGIN, 2) was tried via encode hints
/// but was inconsistent across formats (Aztec/DataMatrix writers don't
/// honor MARGIN the way QR_CODE does), so it was rolled back.
fn matrix_to_png(matrix: &rxing::common::BitMatrix, path: &Path) -> Option<()> {
    let width = matrix.width();
    let height = matrix.height();
    let mut img = GrayImage::new(width, height);
    for y in 0..height {
        for x in 0..width {
            let on = matrix.get(x, y);
            img.put_pixel(x, y, Luma([if on { 0u8 } else { 255u8 }]));
        }
    }
    img.save(path).ok()
}

/// Target render canvas per format. This controls how much of the
/// available window space a barcode fills, since GTK's
/// content-fit=Contain scales the source image to fit its box while
/// preserving this aspect ratio.
///
/// Linear (1D) formats have no inherent height (bar height isn't part
/// of the encoded data), so they get a tall canvas to fill available
/// vertical space. 2D formats (QR/Aztec/Data Matrix) get an equal
/// width/height canvas so no distortion happens regardless of box
/// shape. PDF417 is naturally wide rather than square, so it gets a
/// wide canvas.
///
/// 1D formats render at 1px native height rather than a tall canvas. A
/// height_request floor on the display side was tried first and didn't
/// fix reported fuzziness on a height-squished window; the actual
/// cause is downscale/minification blur from shrinking a tall source
/// image. A 1D barcode has no vertical detail (every row is
/// identical), so upscaling from a single source row loses nothing.
fn target_dimensions(barcode_type: BarcodeType) -> (i32, i32) {
    use BarcodeType::*;
    match barcode_type {
        QrCode | Aztec | DataMatrix => (700, 700),
        Pdf417 => (700, 260),
        Code39 | Code93 | Code128 | Codabar | Itf | Ean8 | Ean13 | UpcA | UpcE => (500, 1),
        NoCode => (500, 220), // unused: NoCode never reaches the renderer
    }
}

/// Same idea as target_dimensions, for the add/edit dialog preview: 1D
/// formats read as a short, wide strip spanning the dialog's width
/// instead of the tall canvas target_dimensions uses. Also 1px native
/// height, same reasoning as target_dimensions. 2D formats and PDF417
/// keep their normal shape.
fn preview_target_dimensions(barcode_type: BarcodeType) -> (i32, i32) {
    use BarcodeType::*;
    match barcode_type {
        Code39 | Code93 | Code128 | Codabar | Itf | Ean8 | Ean13 | UpcA | UpcE => (700, 1),
        other => target_dimensions(other),
    }
}

/// Renders a card's code to a PNG on disk (GTK loads PNG natively via
/// gdk-pixbuf, no extra SVG/rsvg dependency needed). Returns `None` for
/// `NoCode` cards or cards with no stored value.
pub fn render_png(card: &Card) -> Option<PathBuf> {
    let format = card.barcode_type.to_rxing()?;
    if card.code_value.is_empty() {
        return None;
    }
    let (w, h) = target_dimensions(card.barcode_type);
    let writer = MultiFormatWriter::default();
    let matrix = writer.encode(&card.code_value, &format, w, h).ok()?;

    let mut path = std::env::temp_dir();
    path.push(format!("barkeep-{}.png", card.id));
    matrix_to_png(&matrix, &path)?;
    Some(path)
}

/// Same as `render_png`, for the live preview in the add/edit dialog,
/// where there's no saved `Card` yet, just a candidate value + type.
/// `cache_key` only needs to be unique enough to avoid clobbering
/// another open dialog's preview file.
pub fn render_preview_png(value: &str, barcode_type: BarcodeType, cache_key: &str) -> Option<PathBuf> {
    let format = barcode_type.to_rxing()?;
    if value.is_empty() {
        return None;
    }
    let (w, h) = preview_target_dimensions(barcode_type);
    let writer = MultiFormatWriter::default();
    let matrix = writer.encode(value, &format, w, h).ok()?;

    let mut path = std::env::temp_dir();
    path.push(format!("barkeep-preview-{}.png", cache_key));
    matrix_to_png(&matrix, &path)?;
    Some(path)
}

/// Decodes a barcode/QR from an arbitrary image file (photo of a
/// physical card, screenshot of a digital pass), backing the "Scan
/// from Image" add-card flow.
pub fn decode_image(path: &Path) -> Option<(String, BarcodeType)> {
    let img = image::open(path).ok()?.to_luma8();
    let (width, height) = img.dimensions();

    let source = rxing::Luma8LuminanceSource::new(img.into_raw(), width, height);
    let mut bitmap = rxing::BinaryBitmap::new(rxing::common::HybridBinarizer::new(source));

    let mut reader = MultiFormatReader::default();
    let result = reader.decode(&mut bitmap).ok()?;

    let text = result.getText().to_string();
    let format = BarcodeType::from_rxing(result.getBarcodeFormat().to_owned());
    Some((text, format))
}

fn try_decode_luma(data: &[u8], width: u32, height: u32) -> Option<(String, BarcodeType)> {
    let source = rxing::Luma8LuminanceSource::new(data.to_vec(), width, height);
    let mut bitmap = rxing::BinaryBitmap::new(rxing::common::HybridBinarizer::new(source));
    let mut reader = MultiFormatReader::default();
    let result = reader.decode(&mut bitmap).ok()?;
    let text = result.getText().to_string();
    let format = BarcodeType::from_rxing(result.getBarcodeFormat().to_owned());
    Some((text, format))
}

fn rotate_90_cw(data: &[u8], width: u32, height: u32) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            out[x * h + (h - 1 - y)] = data[y * w + x];
        }
    }
    out
}

/// Tries a frame as-is and turned a quarter. The readers handle upside-down
/// codes themselves.
fn decode_luma(data: &[u8], width: u32, height: u32) -> Option<(String, BarcodeType)> {
    try_decode_luma(data, width, height)
        .or_else(|| try_decode_luma(&rotate_90_cw(data, width, height), height, width))
}

/// Doubles a frame's width and height.
fn enlarge(data: &[u8], width: u32, height: u32) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let mut out = Vec::with_capacity(4 * w * h);
    for y in 0..2 * h {
        let row = &data[y / 2 * w..][..w];
        let below = &data[y.div_ceil(2).min(h - 1) * w..][..w];
        for x in 0..2 * w {
            let next = x.div_ceil(2).min(w - 1);
            let x = x / 2;
            let sum = row[x] as u16 + row[next] as u16 + below[x] as u16 + below[next] as u16;
            out.push((sum / 4) as u8);
        }
    }
    out
}

/// Exaggerates each pixel's difference from its surroundings, which
/// recovers bars and modules that an out-of-focus camera has smeared.
fn sharpen(data: &[u8], width: u32, height: u32) -> Vec<u8> {
    const RADIUS: usize = 5;
    const STRENGTH: i32 = 3;
    const AREA: i32 = ((2 * RADIUS + 1) * (2 * RADIUS + 1)) as i32;

    let (w, h) = (width as usize, height as usize);
    let mut out = data.to_vec();
    if w <= 2 * RADIUS || h <= 2 * RADIUS {
        return out;
    }
    let mut columns = vec![0i32; w];
    for row in data.chunks_exact(w).take(2 * RADIUS) {
        for (column, &pixel) in columns.iter_mut().zip(row) {
            *column += pixel as i32;
        }
    }
    for y in RADIUS..h - RADIUS {
        let entering = &data[(y + RADIUS) * w..][..w];
        for (column, &pixel) in columns.iter_mut().zip(entering) {
            *column += pixel as i32;
        }
        let mut sum: i32 = columns[..2 * RADIUS].iter().sum();
        for x in RADIUS..w - RADIUS {
            sum += columns[x + RADIUS];
            let pixel = data[y * w + x] as i32;
            out[y * w + x] = (pixel + STRENGTH * (pixel - sum / AREA)).clamp(0, 255) as u8;
            sum -= columns[x - RADIUS];
        }
        let leaving = &data[(y - RADIUS) * w..][..w];
        for (column, &pixel) in columns.iter_mut().zip(leaving) {
            *column -= pixel as i32;
        }
    }
    out
}

/// Finds a barcode/QR in the grayscale frames of a live camera feed.
/// Every other frame is enlarged and sharpened first, for codes too small
/// or too blurred to read otherwise.
#[derive(Default)]
pub struct FrameScanner {
    enlarge: bool,
    unconfirmed: Option<(String, BarcodeType)>,
}

impl FrameScanner {
    /// `data` must hold exactly `width` bytes per row.
    pub fn scan(&mut self, data: &[u8], width: u32, height: u32) -> Option<(String, BarcodeType)> {
        let found = if self.enlarge {
            let (w, h) = (2 * width, 2 * height);
            decode_luma(&sharpen(&enlarge(data, width, height), w, h), w, h)
        } else {
            decode_luma(data, width, height)
        };
        self.enlarge = !self.enlarge;
        let found = found?;
        // A blurred code can misread as a different, valid one.
        if self.unconfirmed.as_ref() != Some(&found) {
            self.unconfirmed = Some(found);
            return None;
        }
        Some(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: u32 = 720;
    const HEIGHT: u32 = 1280;

    /// A white frame with the code in the middle, `scale` pixels per module.
    fn frame(value: &str, barcode_type: BarcodeType, scale: u32) -> Vec<u8> {
        let matrix = MultiFormatWriter::default()
            .encode(value, &barcode_type.to_rxing().unwrap(), 1, 1)
            .unwrap();
        let rows = if barcode_type.is_linear() { 60 } else { matrix.height() };
        let left = (WIDTH - matrix.width() * scale) / 2;
        let top = (HEIGHT - rows * scale) / 2;
        let mut data = vec![230u8; (WIDTH * HEIGHT) as usize];
        for y in 0..rows * scale {
            for x in 0..matrix.width() * scale {
                if matrix.get(x / scale, (y / scale).min(matrix.height() - 1)) {
                    data[((top + y) * WIDTH + left + x) as usize] = 25;
                }
            }
        }
        data
    }

    #[test]
    fn reads_every_format_at_every_angle() {
        use BarcodeType::*;
        for (barcode_type, value) in [
            (QrCode, "COPPERKETTLE-4821"),
            (Aztec, "COPPERKETTLE-4821"),
            (DataMatrix, "COPPERKETTLE-4821"),
            (Pdf417, "COPPERKETTLE-4821"),
            (Code39, "KETTLE4821"),
            (Code93, "KETTLE4821"),
            (Code128, "KETTLE4821"),
            (Codabar, "48217730"),
            (Itf, "48217730"),
            (Ean8, "96385074"),
            (Ean13, "2004719362587"),
        ] {
            let (mut data, mut width, mut height) = (frame(value, barcode_type, 3), WIDTH, HEIGHT);
            for angle in [0, 90, 180, 270] {
                let found = decode_luma(&data, width, height);
                assert!(
                    found.as_ref().is_some_and(|(text, _)| text.contains(value)),
                    "{barcode_type:?} at {angle}: {found:?}"
                );
                data = rotate_90_cw(&data, width, height);
                std::mem::swap(&mut width, &mut height);
            }
        }
    }

    #[test]
    fn codes_need_two_matching_reads() {
        let first = frame("2004719362587", BarcodeType::Ean13, 3);
        let second = frame("4006381333931", BarcodeType::Ean13, 3);
        let mut scanner = FrameScanner::default();
        assert_eq!(scanner.scan(&first, WIDTH, HEIGHT), None);
        scanner.enlarge = false;
        assert_eq!(scanner.scan(&second, WIDTH, HEIGHT), None);
        scanner.enlarge = false;
        assert_eq!(scanner.scan(&second, WIDTH, HEIGHT).unwrap().0, "4006381333931");
    }

    #[test]
    fn enlarged_pass_reads_codes() {
        let data = frame("COPPERKETTLE-4821", BarcodeType::QrCode, 3);
        let mut scanner = FrameScanner { enlarge: true, ..Default::default() };
        assert_eq!(scanner.scan(&data, WIDTH, HEIGHT), None);
        scanner.enlarge = true;
        assert_eq!(scanner.scan(&data, WIDTH, HEIGHT).unwrap().0, "COPPERKETTLE-4821");
    }
}
