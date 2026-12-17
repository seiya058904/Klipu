const FILE_HEADER: usize = 14;
const INFO_HEADER: usize = 40;
const BI_BITFIELDS: u32 = 3;
const RGBQUAD: usize = 4;

pub const LARGEST_BITMAP: usize = 256 * 1024 * 1024;

const _: () = assert!(7680 * 4320 * 4 < LARGEST_BITMAP);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub size: u32,
    pub width: i32,
    pub height: i32,
    pub bit_count: u16,
    pub compression: u32,
    pub clr_used: u32,
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    bytes
        .get(at..at + 4)
        .map(|four| u32::from_le_bytes([four[0], four[1], four[2], four[3]]))
}

pub fn header(dib: &[u8]) -> Option<Header> {
    let size = u32_at(dib, 0)?;
    if (size as usize) < INFO_HEADER || size as usize > dib.len() {
        return None;
    }
    Some(Header {
        size,
        width: u32_at(dib, 4)? as i32,
        height: u32_at(dib, 8)? as i32,
        bit_count: u16::from_le_bytes([*dib.get(14)?, *dib.get(15)?]),
        compression: u32_at(dib, 16)?,
        clr_used: u32_at(dib, 32)?,
    })
}

const BI_RGB: u32 = 0;

pub fn pixel_offset(dib: &[u8]) -> Option<usize> {
    let head = header(dib)?;
    let mut table = 0usize;

    if head.compression == BI_BITFIELDS && head.size as usize == INFO_HEADER {
        table += 3 * 4;
    }

    if head.bit_count <= 8 {
        let colors = if head.clr_used > 0 {
            head.clr_used
        } else {
            1u32 << head.bit_count
        };
        table = table.checked_add((colors as usize).checked_mul(RGBQUAD)?)?;
    } else if head.clr_used != 0
        && let Some(claimed) = (head.clr_used as usize).checked_mul(RGBQUAD)
        && head
            .size
            .try_into()
            .ok()
            .and_then(|size: usize| size.checked_add(table))
            .and_then(|base| base.checked_add(claimed))
            .is_some_and(|total| total <= dib.len())
    {
        table += claimed;
    }

    let offset = (head.size as usize).checked_add(table)?;
    (offset <= dib.len()).then_some(offset)
}

pub fn as_bmp(dib: &[u8]) -> Option<Vec<u8>> {
    let pixels = pixel_offset(dib)?;
    let mut bmp = Vec::with_capacity(FILE_HEADER + dib.len());
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&((FILE_HEADER + dib.len()) as u32).to_le_bytes());
    bmp.extend_from_slice(&0u16.to_le_bytes());
    bmp.extend_from_slice(&0u16.to_le_bytes());
    bmp.extend_from_slice(&((FILE_HEADER + pixels) as u32).to_le_bytes());
    bmp.extend_from_slice(dib);
    Some(bmp)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alpha {
    Absent,
    Opaque,
    Real,
}

fn pixel_len(head: Header) -> Option<usize> {
    let width = usize::try_from(head.width.unsigned_abs()).ok()?;
    let height = usize::try_from(head.height.unsigned_abs()).ok()?;
    let stride = width
        .checked_mul(usize::from(head.bit_count))?
        .checked_add(31)?
        / 32
        * 4;
    stride.checked_mul(height)
}

fn pixels_of(dib: &[u8]) -> Option<&[u8]> {
    let head = header(dib)?;
    let start = pixel_offset(dib)?;
    let pixels = dib.get(start..)?;
    Some(match pixel_len(head) {
        Some(len) if len <= pixels.len() => &pixels[..len],
        _ => pixels,
    })
}

fn declared_alpha_mask(dib: &[u8], head: Header) -> Option<u32> {
    (head.size as usize >= 56)
        .then(|| u32_at(dib, 52))
        .flatten()
}

pub fn alpha(dib: &[u8]) -> Alpha {
    let Some(head) = header(dib) else {
        return Alpha::Absent;
    };
    if head.bit_count != 32 {
        return Alpha::Absent;
    }
    if declared_alpha_mask(dib, head) == Some(0) {
        return Alpha::Absent;
    }
    let Some(pixels) = pixels_of(dib) else {
        return Alpha::Absent;
    };
    let mut seen_zero = false;
    let mut seen_full = false;
    for chunk in pixels.as_chunks::<4>().0 {
        match chunk[3] {
            0x00 => {
                seen_zero = true;
                if seen_full {
                    return Alpha::Real;
                }
            }
            0xFF => {
                seen_full = true;
                if seen_zero {
                    return Alpha::Real;
                }
            }
            _ => return Alpha::Real,
        }
    }
    Alpha::Opaque
}

fn too_large(len: usize) -> bool {
    len > LARGEST_BITMAP
}

fn standard_bgra_masks(dib: &[u8], head: Header, real_alpha: bool) -> bool {
    if head.compression == BI_RGB {
        return true;
    }
    if head.compression != BI_BITFIELDS {
        return false;
    }
    let masks_ok = u32_at(dib, 40) == Some(0x00FF_0000)
        && u32_at(dib, 44) == Some(0x0000_FF00)
        && u32_at(dib, 48) == Some(0x0000_00FF);
    masks_ok && (!real_alpha || declared_alpha_mask(dib, head).is_none_or(|m| m == 0xFF00_0000))
}

fn fast_png(dib: &[u8], head: Header, real_alpha: bool) -> Option<Vec<u8>> {
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder};

    let width = u32::try_from(head.width).ok()?;
    let height = head.height.unsigned_abs();
    let start = pixel_offset(dib)?;
    let expected = pixel_len(head)?;
    let pixels = dib.get(start..start.checked_add(expected)?)?;
    let w = width as usize;
    let h = height as usize;
    let top_down = head.height < 0;
    let mut out = Vec::new();
    let encoder = PngEncoder::new(&mut out);

    if head.bit_count == 32 && standard_bgra_masks(dib, head, real_alpha) {
        let stride = w * 4;
        if real_alpha {
            let mut rgba = vec![0u8; w.checked_mul(h)?.checked_mul(4)?];
            for y in 0..h {
                let src_y = if top_down { y } else { h - 1 - y };
                let src = &pixels[src_y * stride..(src_y + 1) * stride];
                let dst = &mut rgba[y * stride..(y + 1) * stride];
                for (s, d) in src
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(dst.as_chunks_mut::<4>().0)
                {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    d[3] = s[3];
                }
            }
            encoder
                .write_image(&rgba, width, height, ExtendedColorType::Rgba8)
                .ok()?;
        } else {
            let mut rgb = vec![0u8; w.checked_mul(h)?.checked_mul(3)?];
            for y in 0..h {
                let src_y = if top_down { y } else { h - 1 - y };
                let src = &pixels[src_y * stride..(src_y + 1) * stride];
                let dst = &mut rgb[y * w * 3..(y + 1) * w * 3];
                for (s, d) in src
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(dst.as_chunks_mut::<3>().0)
                {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                }
            }
            encoder
                .write_image(&rgb, width, height, ExtendedColorType::Rgb8)
                .ok()?;
        }
        return Some(out);
    }

    if head.bit_count == 24 && head.compression == BI_RGB {
        let stride = (w * 3 + 3) & !3;
        let mut rgb = vec![0u8; w.checked_mul(h)?.checked_mul(3)?];
        for y in 0..h {
            let src_y = if top_down { y } else { h - 1 - y };
            let src = &pixels[src_y * stride..src_y * stride + w * 3];
            let dst = &mut rgb[y * w * 3..(y + 1) * w * 3];
            for (s, d) in src
                .as_chunks::<3>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<3>().0)
            {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
            }
        }
        encoder
            .write_image(&rgb, width, height, ExtendedColorType::Rgb8)
            .ok()?;
        return Some(out);
    }

    None
}

pub fn to_png(dib: &[u8]) -> Option<Vec<u8>> {
    use image::codecs::png::PngEncoder;

    if too_large(dib.len()) {
        return None;
    }
    let head = header(dib)?;
    if head.width <= 0 || head.height == 0 {
        return None;
    }
    let area = (head.width as usize)
        .checked_mul(head.height.unsigned_abs() as usize)
        .and_then(|pixels| pixels.checked_mul(4));
    if area.is_none_or(too_large) {
        return None;
    }
    let real_alpha = head.bit_count == 32 && alpha(dib) == Alpha::Real;
    if let Some(png) = fast_png(dib, head, real_alpha) {
        return Some(png);
    }
    let mut bmp = as_bmp(dib)?;
    if head.bit_count == 32 && !real_alpha {
        let from = FILE_HEADER + pixel_offset(dib)?;
        let pixels = bmp.get_mut(from..)?;
        let to = pixel_len(head).unwrap_or(pixels.len()).min(pixels.len());
        for chunk in pixels.get_mut(..to)?.as_chunks_mut::<4>().0 {
            chunk[3] = 0xFF;
        }
    }
    let decoded = image::load_from_memory_with_format(&bmp, image::ImageFormat::Bmp).ok()?;
    let mut out = Vec::new();
    let encoder = PngEncoder::new(&mut out);
    decoded.write_with_encoder(encoder).ok().map(|()| out)
}

pub fn from_png(png: &[u8]) -> Option<Vec<u8>> {
    from_encoded(png, image::ImageFormat::Png)
}

pub fn from_jpeg(jpeg: &[u8]) -> Option<Vec<u8>> {
    from_encoded(jpeg, image::ImageFormat::Jpeg)
}

fn from_encoded(encoded: &[u8], format: image::ImageFormat) -> Option<Vec<u8>> {
    if too_large(encoded.len()) {
        return None;
    }
    let mut reading = image::ImageReader::new(std::io::Cursor::new(encoded));
    reading.set_format(format);
    let (wide, high) = reading.into_dimensions().ok()?;
    let area = (wide as usize)
        .checked_mul(high as usize)
        .and_then(|pixels| pixels.checked_mul(4));
    if area.is_none_or(too_large) {
        return None;
    }
    let decoded = image::load_from_memory_with_format(encoded, format).ok()?;
    from_image(&decoded)
}

pub fn from_image(decoded: &image::DynamicImage) -> Option<Vec<u8>> {
    if decoded.width() == 0 || decoded.height() == 0 {
        return None;
    }
    let mut bmp = std::io::Cursor::new(Vec::new());
    decoded.write_to(&mut bmp, image::ImageFormat::Bmp).ok()?;
    let mut bmp = bmp.into_inner();
    if bmp.len() <= FILE_HEADER {
        return None;
    }
    bmp.copy_within(FILE_HEADER.., 0);
    bmp.truncate(bmp.len() - FILE_HEADER);
    Some(bmp)
}

#[cfg(test)]
#[path = "dib_test.rs"]
mod tests;

#[cfg(test)]
#[path = "dib_properties_test.rs"]
mod properties;
