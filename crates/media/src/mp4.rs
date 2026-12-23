//! Writes and checks fragmented MP4 files with a single video track.

use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;

use index::TICKS_PER_S;

/// What a player has to know before the first frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamInfo {
    /// MP4 sample entry including the codec configuration.
    pub entry: Vec<u8>,
    /// Codec as in the `codecs` parameter of a MIME type.
    pub codec: String,
    pub width: u16,
    pub height: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample {
    pub duration: u32,
    /// Display time minus decode time; negative for B-frames.
    pub offset: i32,
    pub key: bool,
    pub data: Vec<u8>,
}

pub(crate) const KEY_FLAGS: u32 = 0x0200_0000;
const OTHER_FLAGS: u32 = 0x0101_0000;
pub(crate) const MATRIX: [u32; 9] = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
/// Largest fragment header that makes sense; protects against damaged files.
const MAX_HEADER: u64 = 16 << 20;

pub(crate) fn put(out: &mut Vec<u8>, values: &[u32]) {
    for v in values {
        out.extend_from_slice(&v.to_be_bytes());
    }
}

pub(crate) fn length(bytes: usize) -> u32 {
    u32::try_from(bytes).unwrap_or(u32::MAX)
}

pub(crate) fn boxed(out: &mut Vec<u8>, kind: &[u8; 4], content: impl FnOnce(&mut Vec<u8>)) {
    let start = out.len();
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(kind);
    content(out);
    let len = length(out.len() - start);
    out[start..start + 4].copy_from_slice(&len.to_be_bytes());
}

/// The track is a video.
pub(crate) fn handler(out: &mut Vec<u8>) {
    boxed(out, b"hdlr", |o| {
        put(o, &[0, 0]);
        o.extend_from_slice(b"vide");
        put(o, &[0, 0, 0]);
        o.extend_from_slice(b"video\0");
    });
}

/// The frames are in the same file.
pub(crate) fn media_information(out: &mut Vec<u8>) {
    boxed(out, b"vmhd", |o| put(o, &[1, 0, 0]));
    boxed(out, b"dinf", |o| {
        boxed(o, b"dref", |o| {
            put(o, &[0, 1]);
            boxed(o, b"url ", |o| put(o, &[1]));
        });
    });
}

/// File header. The codec string is kept in a `free` box, which players skip, so
/// that the index can be rebuilt from the file alone.
pub fn header(info: &StreamInfo) -> Vec<u8> {
    let timescale = length(usize::try_from(TICKS_PER_S).unwrap_or(0));
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    let mut out = Vec::with_capacity(1024);
    boxed(&mut out, b"ftyp", |o| {
        o.extend_from_slice(b"iso6\0\0\0\0iso6mp41");
    });
    boxed(&mut out, b"free", |o| {
        o.extend_from_slice(info.codec.as_bytes())
    });
    boxed(&mut out, b"moov", |o| {
        boxed(o, b"mvhd", |o| {
            put(o, &[0, 0, 0, timescale, 0, 0x0001_0000, 0x0100_0000, 0, 0]);
            put(o, &MATRIX);
            put(o, &[0, 0, 0, 0, 0, 0, 2]);
        });
        boxed(o, b"trak", |o| {
            boxed(o, b"tkhd", |o| {
                put(o, &[3, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
                put(o, &MATRIX);
                put(o, &[width << 16, height << 16]);
            });
            boxed(o, b"mdia", |o| {
                // 0x55c4 is the language code "und".
                boxed(o, b"mdhd", |o| {
                    put(o, &[0, 0, 0, timescale, 0, 0x55c4_0000])
                });
                handler(o);
                boxed(o, b"minf", |o| {
                    media_information(o);
                    boxed(o, b"stbl", |o| {
                        boxed(o, b"stsd", |o| {
                            put(o, &[0, 1]);
                            o.extend_from_slice(&info.entry);
                        });
                        boxed(o, b"stts", |o| put(o, &[0, 0]));
                        boxed(o, b"stsc", |o| put(o, &[0, 0]));
                        boxed(o, b"stsz", |o| put(o, &[0, 0, 0]));
                        boxed(o, b"stco", |o| put(o, &[0, 0]));
                    });
                });
            });
        });
        boxed(o, b"mvex", |o| {
            boxed(o, b"trex", |o| put(o, &[0, 1, 1, 0, 0, 0]));
        });
    });
    out
}

/// One `moof` + `mdat` pair. `start` is the decode time of the first sample.
pub fn fragment(number: u32, start: i64, samples: &[Sample]) -> Vec<u8> {
    let size: usize = samples.iter().map(|s| s.data.len()).sum();
    let mut out = Vec::with_capacity(size + 128 + samples.len() * 16);
    let mut data_offset_at = 0;
    boxed(&mut out, b"moof", |o| {
        boxed(o, b"mfhd", |o| put(o, &[0, number]));
        boxed(o, b"traf", |o| {
            boxed(o, b"tfhd", |o| put(o, &[0x0002_0000, 1]));
            boxed(o, b"tfdt", |o| {
                put(o, &[0x0100_0000]);
                o.extend_from_slice(&start.to_be_bytes());
            });
            boxed(o, b"trun", |o| {
                put(o, &[0x0100_0f01, length(samples.len())]);
                data_offset_at = o.len();
                put(o, &[0]);
                for s in samples {
                    let flags = if s.key { KEY_FLAGS } else { OTHER_FLAGS };
                    put(o, &[s.duration, length(s.data.len()), flags]);
                    o.extend_from_slice(&s.offset.to_be_bytes());
                }
            });
        });
    });
    let data_offset = length(out.len() + 8);
    out[data_offset_at..data_offset_at + 4].copy_from_slice(&data_offset.to_be_bytes());
    boxed(&mut out, b"mdat", |o| {
        for s in samples {
            o.extend_from_slice(&s.data);
        }
    });
    out
}

/// The first picture of a recording as a video of its own, one second long.
/// `None` if a decoder cannot begin with it.
pub fn first_picture(file: &File) -> io::Result<Option<Vec<u8>>> {
    let len = file.metadata()?.len();
    let mut at = 0;
    let mut header = None;
    while let Some(b) = box_at(file, at, len)? {
        match &b.kind {
            b"moov" => header = Some(b.end),
            b"moof" => {
                let (Some(moof), Some(header)) = (read(file, &b)?, header) else {
                    break;
                };
                let trun = find(&moof, &[b"traf", b"trun"]);
                let size =
                    trun.and_then(|t| (number(t, 20)? == KEY_FLAGS).then(|| number(t, 16))?);
                let (Some(size), Some(data)) = (size, box_at(file, b.end, len)?) else {
                    break;
                };
                let picture = BoxAt {
                    end: data.body + u64::from(size),
                    ..data
                };
                if &data.kind != b"mdat" || picture.end > data.end || header > MAX_HEADER {
                    break;
                }
                let mut out = vec![0; usize::try_from(header).unwrap_or(0)];
                file.read_exact_at(&mut out, 0)?;
                let Some(data) = read(file, &picture)? else {
                    break;
                };
                let sample = Sample {
                    duration: length(usize::try_from(TICKS_PER_S).unwrap_or(0)),
                    offset: 0,
                    key: true,
                    data,
                };
                out.extend(fragment(1, 0, &[sample]));
                return Ok(Some(out));
            }
            _ => {}
        }
        at = b.end;
    }
    Ok(None)
}

/// Content of a file, as far as it is complete.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Content {
    pub header: u64,
    /// End of the last complete fragment.
    pub bytes: u64,
    pub start: i64,
    pub duration: i64,
    pub key: bool,
    pub codec: String,
    pub width: u16,
    pub height: u16,
}

#[derive(Clone, Copy)]
pub(crate) struct BoxAt {
    pub kind: [u8; 4],
    pub body: u64,
    pub end: u64,
}

pub(crate) fn box_at(file: &File, at: u64, len: u64) -> io::Result<Option<BoxAt>> {
    if at + 8 > len {
        return Ok(None);
    }
    let mut head = [0; 8];
    file.read_exact_at(&mut head, at)?;
    let [a, b, c, d, kind @ ..] = head;
    let end = at + u64::from(u32::from_be_bytes([a, b, c, d]));
    // Also covers a size of zero, as in blocks lost during a power failure.
    Ok((end >= at + 8 && end <= len).then_some(BoxAt {
        kind,
        body: at + 8,
        end,
    }))
}

pub(crate) fn read(file: &File, b: &BoxAt) -> io::Result<Option<Vec<u8>>> {
    let len = b.end - b.body;
    if len > MAX_HEADER {
        return Ok(None);
    }
    let mut data = vec![0; usize::try_from(len).unwrap_or(0)];
    file.read_exact_at(&mut data, b.body)?;
    Ok(Some(data))
}

/// Content of the first box found by following `path`.
pub(crate) fn find<'a>(mut data: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
    let (kind, rest) = path.split_first()?;
    while data.len() >= 8 {
        let len = usize::try_from(number(data, 0)?).ok()?;
        let body = data.get(8..len)?;
        if data.get(4..8)? == kind.as_slice() {
            return if rest.is_empty() {
                Some(body)
            } else {
                find(body, rest)
            };
        }
        data = data.get(len..)?;
    }
    None
}

pub(crate) fn number(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// Start, duration and whether the first frame is a keyframe.
fn read_moof(moof: &[u8]) -> Option<(i64, i64, bool)> {
    let tfdt = find(moof, &[b"traf", b"tfdt"])?;
    let start = i64::from_be_bytes(tfdt.get(4..12)?.try_into().ok()?);
    let trun = find(moof, &[b"traf", b"trun"])?;
    let count = usize::try_from(number(trun, 4)?).ok()?;
    let entries = trun.get(12..)?;
    if count == 0 || entries.len() != count.checked_mul(16)? {
        return None;
    }
    let duration = entries
        .as_chunks::<16>()
        .0
        .iter()
        .filter_map(|e| number(e, 0))
        .map(i64::from)
        .sum();
    Some((start, duration, number(entries, 8)? == KEY_FLAGS))
}

/// Reads a file written by this module up to the first incomplete fragment.
/// Returns `None` if it holds no video.
pub fn scan(file: &File) -> io::Result<Option<Content>> {
    let len = file.metadata()?.len();
    let mut content = Content::default();
    let mut at = 0;
    let mut pending: Option<(i64, i64, bool)> = None;
    while let Some(b) = box_at(file, at, len)? {
        match &b.kind {
            b"free" if content.codec.is_empty() => {
                let text = read(file, &b)?.unwrap_or_default();
                content.codec = String::from_utf8_lossy(&text).into_owned();
            }
            b"moov" => {
                let Some(moov) = read(file, &b)? else { break };
                let size = find(&moov, &[b"trak", b"tkhd"])
                    .and_then(|t| Some((number(t, 76)?, number(t, 80)?)));
                let Some((width, height)) = size else { break };
                content.width = u16::try_from(width >> 16).unwrap_or(0);
                content.height = u16::try_from(height >> 16).unwrap_or(0);
                content.header = b.end;
            }
            b"moof" if content.header > 0 => {
                let Some(moof) = read(file, &b)? else { break };
                pending = read_moof(&moof);
                if pending.is_none() {
                    break;
                }
            }
            b"mdat" => {
                let Some((start, duration, key)) = pending.take() else {
                    break;
                };
                if content.bytes == 0 {
                    content.start = start;
                    content.key = key;
                }
                content.duration = start + duration - content.start;
                content.bytes = b.end;
            }
            b"ftyp" => {}
            _ => break,
        }
        at = b.end;
    }
    Ok((content.bytes > 0).then_some(content))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn info() -> StreamInfo {
        StreamInfo {
            entry: b"\0\0\0\x08avc1".to_vec(),
            codec: "avc1.640033".into(),
            width: 3840,
            height: 2160,
        }
    }

    fn sample(key: bool) -> Sample {
        Sample {
            duration: 6000,
            offset: 0,
            key,
            data: vec![7; 100],
        }
    }

    fn file(parts: &[&[u8]]) -> File {
        let mut f = tempfile::tempfile().unwrap();
        for p in parts {
            f.write_all(p).unwrap();
        }
        f
    }

    #[test]
    fn the_first_picture_is_a_video_of_its_own() {
        let first = Sample {
            data: vec![9; 50],
            ..sample(true)
        };
        let head = header(&info());
        let part = fragment(5, 7000, &[first.clone(), sample(false)]);
        let picture = first_picture(&file(&[&head, &part])).unwrap().unwrap();
        let alone = Sample {
            duration: 90_000,
            ..first
        };
        assert_eq!(picture, [head.clone(), fragment(1, 0, &[alone])].concat());

        let no_key = fragment(5, 7000, &[sample(false)]);
        assert_eq!(first_picture(&file(&[&head, &no_key])).unwrap(), None);
        assert_eq!(first_picture(&file(&[&head])).unwrap(), None);
        assert_eq!(first_picture(&file(&[&part])).unwrap(), None);
        for cut in 0..part.len() - 1 {
            let _ = first_picture(&file(&[&head, &part[..cut]])).unwrap();
        }
    }

    #[test]
    fn scan_reads_back_what_was_written() {
        let head = header(&info());
        let one = fragment(1, 90_000, &[sample(true), sample(false)]);
        let two = fragment(2, 102_000, &[sample(false)]);
        let c = scan(&file(&[&head, &one, &two])).unwrap().unwrap();
        assert_eq!(c.header, head.len() as u64);
        assert_eq!(c.bytes, (head.len() + one.len() + two.len()) as u64);
        assert_eq!((c.start, c.duration, c.key), (90_000, 18_000, true));
        assert_eq!(
            (c.codec.as_str(), c.width, c.height),
            ("avc1.640033", 3840, 2160)
        );
    }

    #[test]
    fn data_offset_points_at_the_frames() {
        let f = fragment(1, 0, &[sample(true)]);
        let moof = find(&f, &[b"moof"]).unwrap();
        let trun = find(moof, &[b"traf", b"trun"]).unwrap();
        let offset = number(trun, 8).unwrap() as usize;
        assert_eq!(&f[offset..], &[7; 100]);
    }

    #[test]
    fn a_file_cut_anywhere_keeps_its_complete_fragments() {
        let head = header(&info());
        let one = fragment(1, 0, &[sample(true)]);
        let two = fragment(2, 6000, &[sample(false)]);
        let whole = [head.clone(), one.clone(), two].concat();
        let first_end = head.len() + one.len();
        for cut in 0..whole.len() {
            let found = scan(&file(&[&whole[..cut]])).unwrap().map(|c| c.bytes);
            let expected = (cut >= first_end).then_some(first_end as u64);
            assert_eq!(found, expected, "cut at {cut}");
        }
    }

    #[test]
    fn zeros_and_foreign_data_after_the_video_are_ignored() {
        let head = header(&info());
        let one = fragment(1, 0, &[sample(true)]);
        let good = (head.len() + one.len()) as u64;
        for tail in [vec![0; 5000], vec![0xff; 5000], b"\0\0\0\x08mdat".to_vec()] {
            let c = scan(&file(&[&head, &one, &tail])).unwrap().unwrap();
            assert_eq!(c.bytes, good);
        }
        assert_eq!(scan(&file(&[&[0; 4096]])).unwrap(), None);
        assert_eq!(scan(&file(&[b"hello world, no video"])).unwrap(), None);
    }
}
