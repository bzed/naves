// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A stand-in for the EEA's image service of the tree cover density, on this machine.

use std::io::{Cursor, Read, Write};
use std::sync::{Arc, Mutex};

use tiff::encoder::{TiffEncoder, colortype};

/// The value of the pixel whose centre is at (latitude, longitude).
pub(crate) type Values = Arc<dyn Fn(f64, f64) -> u8 + Send + Sync>;

/// What the service answers.
#[derive(Clone)]
pub(crate) enum Answer {
    /// The asked picture.
    Picture(Values),
    /// Status 200 and this body, whatever was asked.
    Body(Vec<u8>),
    /// A picture one column wider than asked.
    Wider,
    /// An RGB picture of the asked size.
    Colour,
    /// A picture of the asked size of another box, made from the asked one (west, south, east, north).
    Moved(fn([f64; 4]) -> [f64; 4]),
    /// A picture that does not say where it lies.
    Untagged,
}

/// One request: the box as west, south, east, north, and the size.
#[derive(Debug, Clone)]
pub(crate) struct Asked {
    pub bbox: [f64; 4],
    pub size: (u32, u32),
    pub query: String,
}

pub(crate) struct Eu {
    pub base: String,
    asked: Arc<Mutex<Vec<Asked>>>,
}

impl Eu {
    pub(crate) fn values(values: impl Fn(f64, f64) -> u8 + Send + Sync + 'static) -> Eu {
        Eu::serve(Answer::Picture(Arc::new(values)))
    }

    pub(crate) fn serve(answer: Answer) -> Eu {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&asked);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut request = Vec::new();
                let mut buf = [0_u8; 4096];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    let Ok(n) = stream.read(&mut buf) else { break };
                    if n == 0 {
                        break;
                    }
                    request.extend(buf.iter().take(n));
                }
                let path = String::from_utf8_lossy(&request)
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_string();
                let (status, body) = match parse(&path) {
                    None => ("404 Not Found", Vec::new()),
                    Some(request) => {
                        let body = picture(&answer, &request);
                        seen.lock().unwrap().push(request);
                        ("200 OK", body)
                    }
                };
                let header = format!(
                    "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                // the client may have stopped reading already
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        Eu {
            base: format!("http://{addr}"),
            asked,
        }
    }

    pub(crate) fn asked(&self) -> Vec<Asked> {
        self.asked.lock().unwrap().clone()
    }
}

/// The box and size of `/exportImage?...`.
fn parse(path: &str) -> Option<Asked> {
    let query = path.strip_prefix("/exportImage?")?;
    let value = |name: &str| {
        query
            .split('&')
            .find_map(|p| p.strip_prefix(name)?.strip_prefix('='))
    };
    let mut bbox = value("bbox")?.split(',').map(|v| v.parse::<f64>().unwrap());
    let bbox = [bbox.next()?, bbox.next()?, bbox.next()?, bbox.next()?];
    let (cols, rows) = value("size")?.split_once(',')?;
    Some(Asked {
        bbox,
        size: (cols.parse().ok()?, rows.parse().ok()?),
        query: query.to_string(),
    })
}

fn picture(answer: &Answer, asked: &Asked) -> Vec<u8> {
    let (mut cols, rows) = asked.size;
    let values = match answer {
        Answer::Body(body) => return body.clone(),
        Answer::Picture(values) => Some(values),
        Answer::Wider => {
            cols += 1;
            None
        }
        Answer::Colour | Answer::Moved(_) | Answer::Untagged => None,
    };
    let [mut west, south, east, mut north] = match answer {
        Answer::Moved(moved) => moved(asked.bbox),
        _ => asked.bbox,
    };
    let (mut dx, mut dy) = (
        (east - west) / f64::from(cols),
        (north - south) / f64::from(rows),
    );
    // as the real service: unless told not to, it widens the box until the pixels are square in degrees
    if !asked.query.contains("adjustAspectRatio=false") {
        let side = dx.max(dy);
        let (x, y) = (f64::midpoint(west, east), f64::midpoint(south, north));
        west = x - side * f64::from(cols) / 2.0;
        north = y + side * f64::from(rows) / 2.0;
        (dx, dy) = (side, side);
    }
    if matches!(answer, Answer::Colour) {
        let mut cursor = Cursor::new(Vec::new());
        let data = vec![0; (cols * rows * 3) as usize];
        TiffEncoder::new(&mut cursor)
            .unwrap()
            .write_image::<colortype::RGB8>(cols, rows, &data)
            .unwrap();
        return cursor.into_inner();
    }
    let mut data = Vec::with_capacity((cols * rows) as usize);
    for row in 0..rows {
        let lat = north - (f64::from(row) + 0.5) * dy;
        for col in 0..cols {
            let lon = west + (f64::from(col) + 0.5) * dx;
            data.push(values.map_or(50, |v| v(lat, lon)));
        }
    }
    let place = (!matches!(answer, Answer::Untagged)).then_some([west, north, dx, dy]);
    tiled(cols, rows, TILE, &data, place)
}

/// Pixels per side of a tile, as the service's answers have.
const TILE: u32 = 128;

/// Where the two tables of a [`tiled`] picture begin: the offsets, then as many byte counts.
pub(crate) fn tables_at(place: bool) -> usize {
    8 + 2 + (11 + 2 * usize::from(place)) * 12 + 4
}

/// An 8-bit TIFF as the service makes it: uncompressed tiles of `tile` pixels, and a tile that is all zeros left out
/// (offset and byte count 0). `place` is west, north and the pixel size east and north.
pub(crate) fn tiled(
    cols: u32,
    rows: u32,
    tile: u32,
    data: &[u8],
    place: Option<[f64; 4]>,
) -> Vec<u8> {
    let (across, down) = (cols.div_ceil(tile), rows.div_ceil(tile));
    let mut tiles = Vec::new();
    for tile_row in 0..down {
        for tile_col in 0..across {
            let mut pixels = vec![0_u8; (tile * tile) as usize];
            for y in 0..tile.min(rows - tile_row * tile) {
                for x in 0..tile.min(cols - tile_col * tile) {
                    let from = (tile_row * tile + y) * cols + tile_col * tile + x;
                    pixels[(y * tile + x) as usize] = data[from as usize];
                }
            }
            tiles.push(pixels.iter().any(|&v| v != 0).then_some(pixels));
        }
    }
    let count = across * down;
    let entries = 11 + 2 * u32::from(place.is_some());
    // header, directory, the two tables, the doubles of the place and the tiles
    let tables = u32::try_from(tables_at(place.is_some())).unwrap();
    let doubles = tables + 8 * count;
    let mut at = doubles + place.map_or(0, |_| 9 * 8);
    let (mut offsets, mut counts) = (Vec::new(), Vec::new());
    for pixels in &tiles {
        let length = if pixels.is_some() { tile * tile } else { 0 };
        offsets.push(if length == 0 { 0 } else { at });
        counts.push(length);
        at += length;
    }
    let mut out = b"II*\0".to_vec();
    out.extend(8_u32.to_le_bytes());
    out.extend(u16::try_from(entries).unwrap().to_le_bytes());
    // a table of one value is in the entry itself
    let table = |place: u32, values: &[u32]| if count == 1 { values[0] } else { place };
    let mut directory = vec![
        (256_u16, 4_u16, 1, cols),
        (257, 4, 1, rows),
        (258, 3, 1, 8),
        (259, 3, 1, 1),
        (262, 3, 1, 1),
        (277, 3, 1, 1),
        (322, 3, 1, tile),
        (323, 3, 1, tile),
        (324, 4, count, table(tables, &offsets)),
        (325, 4, count, table(tables + 4 * count, &counts)),
        (339, 3, 1, 1),
    ];
    if place.is_some() {
        // ModelPixelScale and ModelTiepoint
        directory.push((33550, 12, 3, doubles));
        directory.push((33922, 12, 6, doubles + 3 * 8));
    }
    directory.sort_unstable();
    for (tag, kind, number, value) in directory {
        out.extend(tag.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(number.to_le_bytes());
        out.extend(value.to_le_bytes());
    }
    out.extend(0_u32.to_le_bytes());
    for value in offsets.iter().chain(&counts) {
        out.extend(value.to_le_bytes());
    }
    if let Some([west, north, dx, dy]) = place {
        for value in [dx, dy, 0.0, 0.0, 0.0, 0.0, west, north, 0.0] {
            out.extend(value.to_le_bytes());
        }
    }
    for pixels in tiles.into_iter().flatten() {
        out.extend(pixels);
    }
    out
}
