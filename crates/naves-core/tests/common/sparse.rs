// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A GeoTIFF writer that can leave blocks out, as GDAL does with `SPARSE_OK=TRUE`.

/// The side of the image in pixels.
const SIDE: u32 = 64;
/// Both layouts below have this many blocks of this many bytes.
const BLOCKS: u32 = 4;
const BLOCK_BYTES: u32 = SIDE * SIDE / BLOCKS;

const SHORT: u16 = 3;
const LONG: u16 = 4;
const DOUBLE: u16 = 12;

/// An uncompressed 64 x 64 EPSG:4326 GeoTIFF with its north-western corner at (`west`, `north`) and `pixel`
/// degrees per pixel. Every stored pixel is `value`; the block `hole` has offset and byte count 0. The blocks
/// are four strips of 16 rows, or four tiles of 32 x 32 pixels in reading order.
pub fn geotiff(
    (west, north): (f64, f64),
    pixel: f64,
    value: u8,
    tiled: bool,
    hole: Option<u32>,
) -> Vec<u8> {
    // the header, then the pixels, then the values too long for their entry, then the directory
    let mut file = b"II\x2a\x00\x00\x00\x00\x00".to_vec();
    let (mut offsets, mut counts) = (Vec::new(), Vec::new());
    for block in 0..BLOCKS {
        let (offset, count) = if hole == Some(block) {
            (0, 0)
        } else {
            let offset = u32::try_from(file.len()).unwrap();
            file.resize(file.len() + BLOCK_BYTES as usize, value);
            (offset, BLOCK_BYTES)
        };
        offsets.extend(offset.to_le_bytes());
        counts.extend(count.to_le_bytes());
    }
    let short = |v: u16| v.to_le_bytes().to_vec();
    let long = |v: u32| v.to_le_bytes().to_vec();
    let doubles = |v: &[f64]| v.iter().flat_map(|d| d.to_le_bytes()).collect::<Vec<u8>>();
    let keys: [u16; 16] = [1, 1, 0, 3, 1024, 0, 1, 2, 1025, 0, 1, 1, 2048, 0, 1, 4326];
    let mut entries: Vec<(u16, u16, u32, Vec<u8>)> = vec![
        (256, LONG, 1, long(SIDE)),
        (257, LONG, 1, long(SIDE)),
        (258, SHORT, 1, short(8)),
        (259, SHORT, 1, short(1)),
        (262, SHORT, 1, short(1)),
        (277, SHORT, 1, short(1)),
        (33550, DOUBLE, 3, doubles(&[pixel, pixel, 0.0])),
        (
            33922,
            DOUBLE,
            6,
            doubles(&[0.0, 0.0, 0.0, west, north, 0.0]),
        ),
        (
            34735,
            SHORT,
            16,
            keys.iter().flat_map(|k| k.to_le_bytes()).collect(),
        ),
    ];
    if tiled {
        entries.extend([
            (322, LONG, 1, long(SIDE / 2)),
            (323, LONG, 1, long(SIDE / 2)),
            (324, LONG, BLOCKS, offsets),
            (325, LONG, BLOCKS, counts),
        ]);
    } else {
        entries.extend([
            (273, LONG, BLOCKS, offsets),
            (278, LONG, 1, long(SIDE / BLOCKS)),
            (279, LONG, BLOCKS, counts),
        ]);
    }
    entries.sort_by_key(|entry| entry.0);
    let mut directory = u16::try_from(entries.len()).unwrap().to_le_bytes().to_vec();
    for (tag, kind, count, mut data) in entries {
        directory.extend(tag.to_le_bytes());
        directory.extend(kind.to_le_bytes());
        directory.extend(count.to_le_bytes());
        if data.len() > 4 {
            let at = u32::try_from(file.len()).unwrap();
            file.append(&mut data);
            data = at.to_le_bytes().to_vec();
        }
        data.resize(4, 0);
        directory.extend(data);
    }
    directory.extend([0; 4]);
    let at = u32::try_from(file.len()).unwrap();
    file.splice(4..8, at.to_le_bytes());
    file.extend(directory);
    file
}
