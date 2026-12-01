// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The pictures a tool call of the agent brings: decoded once into a texture, and refused in words when they are
//! too large to draw or are not a PNG at all.
//!
//! A picture of an agent is untrusted, so its size is read from the header and checked before anything is decoded:
//! a PNG that says it is 60 000 × 60 000 pixels must not be expanded at all (spec 5.6, 8 MiB and 4 096 px a side).

use eframe::egui;

/// The widest and tallest picture that is drawn, in pixels.
pub const MAX_SIDE: u32 = 4_096;

/// What a PNG starts with.
const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// What is said instead of a picture that is not drawn: the kind the agent gave and, when the header could be read,
/// its size.
#[must_use]
pub fn refused(mime: &str) -> String {
    format!("A picture ({mime}), not shown")
}

/// What is said instead of a picture whose bytes are no PNG.
#[must_use]
pub fn unreadable(mime: &str) -> String {
    format!("A picture ({mime}), not shown: it cannot be read")
}

/// Decodes a picture of a tool call into what the panel draws.
///
/// # Errors
///
/// The words of the refusal, for people: a kind other than PNG, a picture larger than [`MAX_SIDE`] a side, or bytes
/// that are no readable PNG.
pub fn decode(mime: &str, bytes: &[u8]) -> Result<egui::ColorImage, String> {
    if !mime.eq_ignore_ascii_case("image/png") {
        return Err(refused(mime));
    }
    let (width, height) = size(bytes).ok_or_else(|| unreadable(mime))?;
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(format!(
            "A picture ({mime}, {width} × {height} px), not shown: at most {MAX_SIDE} px a side."
        ));
    }
    let picture = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map_err(|_| unreadable(mime))?;
    let rgba = picture.to_rgba8();
    let (width, height) = rgba.dimensions();
    let (Ok(width), Ok(height)) = (usize::try_from(width), usize::try_from(height)) else {
        return Err(unreadable(mime));
    };
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        [width, height],
        rgba.as_raw(),
    ))
}

/// The size the header of a PNG claims, before any of it is decoded.
fn size(bytes: &[u8]) -> Option<(u32, u32)> {
    if !bytes.starts_with(&SIGNATURE) {
        return None;
    }
    // the first chunk of a PNG is its image header, which holds the width and the height first
    if bytes.get(12..16)? != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?);
    let height = u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?);
    Some((width, height))
}

/// The texture of a picture, decoded the first time and kept by `name` afterwards: the panel draws the same picture
/// in every frame, and a picture of a conversation before is not drawn for one of this one (`name` holds the
/// conversation's generation and the entry's place in it).
///
/// # Errors
///
/// The words of the refusal when the picture is not drawn.
pub fn texture(
    ui: &mut egui::Ui,
    name: &str,
    mime: &str,
    bytes: &[u8],
) -> Result<egui::TextureHandle, String> {
    let ctx = ui.ctx().clone();
    let id = egui::Id::unique(("chat-picture", name));
    ui.data_mut(|data| {
        data.get_temp_mut_or_insert_with(id, || {
            decode(mime, bytes)
                .map(|image| ctx.load_texture(name, image, egui::TextureOptions::LINEAR))
        })
        .clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real PNG of `width` × `height` pixels, encoded by the `image` crate.
    fn png(width: u32, height: u32) -> Vec<u8> {
        let picture = image::RgbaImage::from_pixel(width, height, image::Rgba([90, 120, 60, 255]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(picture)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    #[test]
    fn a_png_is_decoded() {
        let image = decode("image/png", &png(3, 2)).unwrap();
        assert_eq!(image.size, [3, 2]);
        // the colour of the source picture is what ends up in the image the panel draws
        let pixel = image.pixels.first().unwrap();
        assert!(pixel.r() > pixel.b(), "{pixel:?}");
    }

    #[test]
    fn another_kind_is_refused() {
        for mime in ["image/jpeg", "image/gif", "text/plain"] {
            assert_eq!(
                decode(mime, &png(2, 2)).unwrap_err(),
                format!("A picture ({mime}), not shown"),
                "{mime} is not drawn"
            );
        }
        // the kind is compared without its case
        assert!(decode("IMAGE/PNG", &png(2, 2)).is_ok());
    }

    #[test]
    fn a_huge_picture_is_refused_from_its_header() {
        let mut bytes = SIGNATURE.to_vec();
        bytes.extend_from_slice(&13_u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&60_000_u32.to_be_bytes());
        bytes.extend_from_slice(&60_000_u32.to_be_bytes());
        assert_eq!(
            decode("image/png", &bytes).unwrap_err(),
            "A picture (image/png, 60000 × 60000 px), not shown: at most 4096 px a side."
        );
    }

    #[test]
    fn bytes_that_are_no_png_are_refused() {
        for bytes in [
            b"not a png".to_vec(),
            Vec::new(),
            SIGNATURE.to_vec(),
            png(2, 2).get(..16).unwrap().to_vec(),
        ] {
            assert_eq!(
                decode("image/png", &bytes).unwrap_err(),
                "A picture (image/png), not shown: it cannot be read"
            );
        }
        // a header that holds a size, but no picture behind it
        let mut cut = SIGNATURE.to_vec();
        cut.extend_from_slice(&13_u32.to_be_bytes());
        cut.extend_from_slice(b"IHDR");
        cut.extend_from_slice(&2_u32.to_be_bytes());
        cut.extend_from_slice(&2_u32.to_be_bytes());
        assert_eq!(
            decode("image/png", &cut).unwrap_err(),
            "A picture (image/png), not shown: it cannot be read"
        );
    }
}
