//! Recorded frames in the form that decoders take: with start codes (Annex B).

use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;

const START: [u8; 4] = [0, 0, 0, 1];
/// Of a frame. Key frames of cameras with 4K have about 1 MB.
const MOST_BYTES: u32 = 32 << 20;

/// What has to be decoded to see one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub h265: bool,
    /// Settings of the stream, wanted before the first frame.
    pub parameters: Vec<u8>,
    /// From a key frame to the last one before the moment.
    pub frames: Vec<Stored>,
}

/// A frame on the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    /// Wall clock, when it is to be shown.
    pub ms: i64,
    pub(crate) path: PathBuf,
    pub(crate) at: u64,
    pub(crate) size: u32,
}

impl Stored {
    pub fn read(&self) -> io::Result<Vec<u8>> {
        let wrong = || io::Error::new(io::ErrorKind::InvalidData, "a frame is damaged");
        if self.size > MOST_BYTES {
            return Err(wrong());
        }
        let mut data = vec![0; usize::try_from(self.size).map_err(|_| wrong())?];
        File::open(&self.path)?.read_exact_at(&mut data, self.at)?;
        with_start_codes(&mut data).ok_or_else(wrong)?;
        Ok(data)
    }
}

/// Lengths of the parts have four bytes, as many as a start code.
fn with_start_codes(data: &mut [u8]) -> Option<()> {
    let mut rest = data;
    while !rest.is_empty() {
        let (length, more) = rest.split_first_chunk_mut::<4>()?;
        let size = usize::try_from(u32::from_be_bytes(*length)).ok()?;
        *length = START;
        rest = more.get_mut(size..)?;
    }
    Some(())
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }
    fn byte(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }
    /// Something with its length in two bytes before it.
    fn unit(&mut self, out: &mut Vec<u8>) -> Option<()> {
        let length = u16::from_be_bytes(self.take(2)?.try_into().ok()?);
        out.extend(START);
        out.extend(self.take(length.into())?);
        Some(())
    }
}

/// Reads the description of the stream (`avc1` or `hvc1` in `stsd`).
pub(crate) fn parameters(entry: &[u8]) -> Option<(bool, Vec<u8>)> {
    // A box with 78 bytes about the picture, then more boxes.
    let mut inside = Reader(entry.get(8 + 78..)?);
    loop {
        let size = u32::from_be_bytes(inside.take(4)?.try_into().ok()?);
        let name = inside.take(4)?;
        let content = inside.take(usize::try_from(size).ok()?.checked_sub(8)?)?;
        let mut out = Vec::new();
        let mut content = Reader(content);
        match name {
            b"avcC" => {
                let head = content.take(5)?;
                if head.get(4)? & 3 != 3 {
                    return None;
                }
                for mask in [0x1F, 0xFF] {
                    for _ in 0..content.byte()? & mask {
                        content.unit(&mut out)?;
                    }
                }
                return Some((false, out));
            }
            b"hvcC" => {
                let head = content.take(22)?;
                if head.get(21)? & 3 != 3 {
                    return None;
                }
                for _ in 0..content.byte()? {
                    let head = content.take(3)?;
                    for _ in 0..u16::from_be_bytes(head.get(1..)?.try_into().ok()?) {
                        content.unit(&mut out)?;
                    }
                }
                return Some((true, out));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &[u8; 4], content: &[u8]) -> Vec<u8> {
        let mut out = vec![0; 86];
        for (name, content) in [(b"pasp", &[0; 8][..]), (name, content)] {
            out.extend((content.len() as u32 + 8).to_be_bytes());
            out.extend(name);
            out.extend(content);
        }
        out
    }

    #[test]
    fn settings_of_both_codecs_are_found() {
        let avc = [1, 77, 0, 51, 0xFF, 0xE1, 0, 2, 0x67, 9, 1, 0, 1, 0x68];
        let wanted = vec![0, 0, 0, 1, 0x67, 9, 0, 0, 0, 1, 0x68];
        assert_eq!(parameters(&entry(b"avcC", &avc)), Some((false, wanted)));
        let mut hevc = vec![0; 21];
        hevc.extend([3, 2, 0x20, 0, 1, 0, 1, 0x40, 0x21, 0, 1, 0, 2, 0x42, 7]);
        let wanted = vec![0, 0, 0, 1, 0x40, 0, 0, 0, 1, 0x42, 7];
        assert_eq!(parameters(&entry(b"hvcC", &hevc)), Some((true, wanted)));
    }

    #[test]
    fn damaged_settings_are_refused() {
        let avc = [1, 77, 0, 51, 0xFF, 0xE1, 0, 200, 0x67];
        assert_eq!(parameters(&entry(b"avcC", &avc)), None);
        // Lengths of two bytes.
        assert_eq!(
            parameters(&entry(b"avcC", &[1, 77, 0, 51, 0xFD, 0xE0, 0])),
            None
        );
        assert_eq!(parameters(&entry(b"free", &[])), None);
        assert_eq!(parameters(&[0; 9]), None);
    }

    #[test]
    fn lengths_become_start_codes() {
        let mut data = [0, 0, 0, 2, 5, 6, 0, 0, 0, 1, 7];
        with_start_codes(&mut data).unwrap();
        assert_eq!(data, [0, 0, 0, 1, 5, 6, 0, 0, 0, 1, 7]);
        for mut bad in [vec![0, 0, 0, 9, 1], vec![0, 0, 1]] {
            assert_eq!(with_start_codes(&mut bad), None);
        }
    }
}
