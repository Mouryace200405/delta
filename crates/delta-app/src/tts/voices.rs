//! Voice style packs.
//!
//! `voices_en.npz` is a zip of one `.npy` per voice, each a float32
//! `[510, 256]` table with a row per input token count: the model reads the row
//! matching the length of what it is about to say. Both zip entries and numpy
//! arrays are read here directly — the files are stored uncompressed, and a
//! `[510, 256]` float32 table is a header away from a plain run of floats.

/// One voice's style table.
pub struct Pack {
    pub rows: usize,
    pub cols: usize,
    data: Vec<f32>,
}

impl Pack {
    /// The style vector for a given token count.
    pub fn row(&self, index: usize) -> &[f32] {
        let index = index.min(self.rows.saturating_sub(1));
        let start = index * self.cols;
        &self.data[start..start + self.cols]
    }
}

/// Read one voice out of a `.npz` pack, by the name its entry is filed under
/// (`eleanor.npy` for the voice `eleanor`).
pub fn load(npz: &[u8], voice: &str) -> Result<Pack, String> {
    let want = format!("{}.npy", voice.to_lowercase());
    let mut available = Vec::new();

    let member = read_zip(npz, |name| {
        let stem = name.trim_end_matches(".npy").to_lowercase();
        available.push(stem.clone());
        stem == voice.to_lowercase() || name.eq_ignore_ascii_case(&want)
    })
    .ok_or_else(|| {
        if available.is_empty() {
            "the voice pack holds no voices".to_string()
        } else {
            format!(
                "no voice named {voice} in the pack (it has {})",
                available.join(", ")
            )
        }
    })?;

    parse_npy(member)
}

/// The text of a stored (uncompressed) zip entry found by `matches`.
fn read_zip<'a>(zip: &'a [u8], mut matches: impl FnMut(&str) -> bool) -> Option<&'a [u8]> {
    let eocd = find_last(zip, b"PK\x05\x06")?;
    if eocd + 22 > zip.len() {
        return None;
    }
    let count = u16::from_le_bytes([zip[eocd + 10], zip[eocd + 11]]) as usize;
    let mut at = u32::from_le_bytes([
        zip[eocd + 16],
        zip[eocd + 17],
        zip[eocd + 18],
        zip[eocd + 19],
    ]) as usize;

    for _ in 0..count {
        if at + 46 > zip.len() || &zip[at..at + 4] != b"PK\x01\x02" {
            return None;
        }
        let method = u16::from_le_bytes([zip[at + 10], zip[at + 11]]);
        let compressed = u32::from_le_bytes([
            zip[at + 20],
            zip[at + 21],
            zip[at + 22],
            zip[at + 23],
        ]) as usize;
        let name_len = u16::from_le_bytes([zip[at + 28], zip[at + 29]]) as usize;
        let extra_len = u16::from_le_bytes([zip[at + 30], zip[at + 31]]) as usize;
        let comment_len = u16::from_le_bytes([zip[at + 32], zip[at + 33]]) as usize;
        let local = u32::from_le_bytes([
            zip[at + 42],
            zip[at + 43],
            zip[at + 44],
            zip[at + 45],
        ]) as usize;

        let name_bytes = zip.get(at + 46..at + 46 + name_len)?;
        let name = std::str::from_utf8(name_bytes).ok()?;

        if matches(name) && method == 0 {
            if local + 30 > zip.len() || &zip[local..local + 4] != b"PK\x03\x04" {
                return None;
            }
            let local_name = u16::from_le_bytes([zip[local + 26], zip[local + 27]]) as usize;
            let local_extra = u16::from_le_bytes([zip[local + 28], zip[local + 29]]) as usize;
            let start = local + 30 + local_name + local_extra;
            return zip.get(start..start + compressed);
        }

        at += 46 + name_len + extra_len + comment_len;
    }
    None
}

fn find_last(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .rposition(|window| window == needle)
}

/// A `.npy` array of floats, as one flat run of `f32`.
fn parse_npy(bytes: &[u8]) -> Result<Pack, String> {
    if bytes.len() < 10 || &bytes[..6] != b"\x93NUMPY" {
        return Err("the voice pack is not a numpy array".to_string());
    }
    let major = bytes[6];
    let (header_start, header_len) = if major == 1 {
        (10usize, u16::from_le_bytes([bytes[8], bytes[9]]) as usize)
    } else {
        if bytes.len() < 12 {
            return Err("the voice pack header is cut short".to_string());
        }
        (
            12usize,
            u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize,
        )
    };
    let header_end = header_start + header_len;
    let header = bytes
        .get(header_start..header_end)
        .and_then(|text| std::str::from_utf8(text).ok())
        .ok_or_else(|| "the voice pack header is unreadable".to_string())?;

    let float = header
        .split_once("'descr'")
        .and_then(|(_, rest)| rest.split_once('\''))
        .and_then(|(_, rest)| rest.split_once('\''))
        .map(|(kind, _)| kind.trim().to_string())
        .ok_or_else(|| "the voice pack has no element type".to_string())?;

    let shape_text = header
        .split("shape")
        .nth(1)
        .ok_or_else(|| "the voice pack has no shape".to_string())?;
    let shape_text = shape_text
        .split_once('(')
        .and_then(|(_, rest)| rest.split_once(')'))
        .map(|(inside, _)| inside)
        .ok_or_else(|| "the voice pack has no shape".to_string())?;
    let shape: Vec<usize> = shape_text
        .split(',')
        .filter_map(|part| part.trim().parse::<usize>().ok())
        .collect();
    if shape.len() != 2 {
        return Err(format!("the voice pack is shaped {:?}, not a table", shape));
    }
    let (rows, cols) = (shape[0], shape[1]);
    let count = rows * cols;

    let data = bytes
        .get(header_end..)
        .ok_or_else(|| "the voice pack ends before its data".to_string())?;

    let floats = match float.as_str() {
        "<f4" | "|f4" => {
            if data.len() < count * 4 {
                return Err("the voice pack is shorter than its shape".to_string());
            }
            (0..count)
                .map(|index| {
                    let at = index * 4;
                    f32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
                })
                .collect()
        }
        "<f8" | "|f8" => {
            if data.len() < count * 8 {
                return Err("the voice pack is shorter than its shape".to_string());
            }
            (0..count)
                .map(|index| {
                    let at = index * 8;
                    f64::from_le_bytes([
                        data[at],
                        data[at + 1],
                        data[at + 2],
                        data[at + 3],
                        data[at + 4],
                        data[at + 5],
                        data[at + 6],
                        data[at + 7],
                    ]) as f32
                })
                .collect()
        }
        other => return Err(format!("the voice pack holds {other}, not floats")),
    };

    Ok(Pack {
        rows,
        cols,
        data: floats,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A store-only zip with one member, the way numpy writes an `.npz`.
    fn zip_of(name: &str, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(body);
        let local_len = out.len();

        out.extend_from_slice(b"PK\x01\x02");
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        let dir_len = out.len() - local_len;

        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&(dir_len as u32).to_le_bytes());
        out.extend_from_slice(&(local_len as u32).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn npy(rows: usize, cols: usize, values: &[f32]) -> Vec<u8> {
        let mut header = format!(
            "{{'descr': '<f4', 'fortran_order': False, 'shape': ({rows}, {cols}), }}"
        );
        // numpy pads the header to a multiple of 64 bytes, ending with a newline.
        while (10 + header.len() + 1) % 64 != 0 {
            header.push(' ');
        }
        header.push('\n');

        let mut out = Vec::new();
        out.extend_from_slice(b"\x93NUMPY\x01\x00");
        out.extend_from_slice(&(header.len() as u16).to_le_bytes());
        out.extend_from_slice(header.as_bytes());
        for value in values {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out
    }

    #[test]
    fn a_voice_is_read_out_of_the_pack() {
        let values: Vec<f32> = (0..12).map(|index| index as f32).collect();
        let npz = zip_of("eleanor.npy", &npy(3, 4, &values));

        let pack = load(&npz, "eleanor").expect("the voice");
        assert_eq!((pack.rows, pack.cols), (3, 4));
        assert_eq!(pack.row(0), &[0.0, 1.0, 2.0, 3.0]);
        assert_eq!(pack.row(2), &[8.0, 9.0, 10.0, 11.0]);
        assert_eq!(pack.row(9), &[8.0, 9.0, 10.0, 11.0], "past the end clamps");
    }

    #[test]
    fn a_missing_voice_names_the_ones_there() {
        let values: Vec<f32> = (0..4).map(|index| index as f32).collect();
        let npz = zip_of("edith.npy", &npy(2, 2, &values));
        let err = match load(&npz, "eleanor") {
            Err(err) => err,
            Ok(_) => panic!("a voice that is not in the pack cannot be loaded"),
        };
        assert!(err.contains("edith"), "the error lists the voices: {err}");
    }
}
