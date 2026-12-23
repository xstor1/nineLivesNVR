//! Writes and checks fragmented MP4 files: a video track and, if wanted, sound.

use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;

use h264_reader::avcc::AvcDecoderConfigurationRecord;
use h264_reader::nal::sps::SeqParameterSet;
use h264_reader::nal::{Nal, RefNal};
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
    pub sound: Option<Sound>,
}

/// The same for the sound that belongs to a video.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sound {
    pub entry: Vec<u8>,
    pub codec: String,
}

impl StreamInfo {
    /// Everything that is in the file, as in the `codecs` parameter.
    pub fn codecs(&self) -> String {
        match &self.sound {
            Some(sound) => format!("{},{}", self.codec, sound.codec),
            None => self.codec.clone(),
        }
    }

    /// Whether video of `other` can follow in a file that begins with this one.
    /// Some cameras change the frame rate they announce many times an hour, but
    /// here each frame has its own duration.
    pub fn suits(&self, other: &Self) -> bool {
        let decoding = |i: &Self| parameters_without_timing(&i.entry);
        self == other
            || (&self.codec, self.width, self.height, &self.sound)
                == (&other.codec, other.width, other.height, &other.sound)
                && decoding(self).is_some_and(|p| Some(p) == decoding(other))
    }
}

/// What a decoder of H.264 needs, from a sample entry. `None` if it is another
/// codec or cannot be read.
fn parameters_without_timing(entry: &[u8]) -> Option<(Vec<SeqParameterSet>, Vec<Vec<u8>>)> {
    let name = entry.windows(4).position(|w| w == b"avcC")?;
    let start = name.checked_sub(4)?;
    let length = u32::from_be_bytes(entry.get(start..name)?.try_into().ok()?);
    let end = start.checked_add(usize::try_from(length).ok()?)?;
    let record = AvcDecoderConfigurationRecord::try_from(entry.get(name + 4..end)?).ok()?;
    let mut sequence = Vec::new();
    for sps in record.sequence_parameter_sets() {
        let nal = RefNal::new(sps.ok()?, &[], true);
        let mut sps = SeqParameterSet::from_bits(nal.rbsp_bits()).ok()?;
        if let Some(vui) = &mut sps.vui_parameters {
            vui.timing_info = None;
        }
        sequence.push(sps);
    }
    let picture = record.picture_parameter_sets();
    let picture = picture.map(|p| p.ok().map(<[u8]>::to_vec));
    Some((sequence, picture.collect::<Option<_>>()?))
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

/// The video is the first track of each file, the sound the second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Video,
    Sound,
}

impl Kind {
    pub fn number(self) -> u32 {
        match self {
            Self::Video => 1,
            Self::Sound => 2,
        }
    }
    /// How loud the track is, as `tkhd` wants it.
    pub fn volume(self) -> u32 {
        match self {
            Self::Video => 0,
            Self::Sound => 0x0100_0000,
        }
    }
}

pub(crate) fn handler(out: &mut Vec<u8>, kind: Kind) {
    let (short, name) = match kind {
        Kind::Video => (b"vide", b"video\0"),
        Kind::Sound => (b"soun", b"sound\0"),
    };
    boxed(out, b"hdlr", |o| {
        put(o, &[0, 0]);
        o.extend_from_slice(short);
        put(o, &[0, 0, 0]);
        o.extend_from_slice(name);
    });
}

/// The frames are in the same file.
pub(crate) fn media_information(out: &mut Vec<u8>, kind: Kind) {
    match kind {
        Kind::Video => boxed(out, b"vmhd", |o| put(o, &[1, 0, 0])),
        Kind::Sound => boxed(out, b"smhd", |o| put(o, &[0, 0])),
    }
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
        o.extend_from_slice(info.codecs().as_bytes())
    });
    boxed(&mut out, b"moov", |o| {
        boxed(o, b"mvhd", |o| {
            put(o, &[0, 0, 0, timescale, 0, 0x0001_0000, 0x0100_0000, 0, 0]);
            put(o, &MATRIX);
            let next = if info.sound.is_some() { 3 } else { 2 };
            put(o, &[0, 0, 0, 0, 0, 0, next]);
        });
        empty_track(o, Kind::Video, &info.entry, width << 16, height << 16);
        if let Some(sound) = &info.sound {
            empty_track(o, Kind::Sound, &sound.entry, 0, 0);
        }
        boxed(o, b"mvex", |o| {
            boxed(o, b"trex", |o| put(o, &[0, 1, 1, 0, 0, 0]));
            if info.sound.is_some() {
                boxed(o, b"trex", |o| put(o, &[0, 2, 1, 0, 0, 0]));
            }
        });
    });
    out
}

/// Describes a track whose samples are in the fragments.
fn empty_track(out: &mut Vec<u8>, kind: Kind, entry: &[u8], width: u32, height: u32) {
    let timescale = length(usize::try_from(TICKS_PER_S).unwrap_or(0));
    boxed(out, b"trak", |o| {
        boxed(o, b"tkhd", |o| {
            put(o, &[3, 0, 0, kind.number(), 0, 0, 0, 0, 0, kind.volume()]);
            put(o, &MATRIX);
            put(o, &[width, height]);
        });
        boxed(o, b"mdia", |o| {
            // 0x55c4 is the language code "und".
            boxed(o, b"mdhd", |o| {
                put(o, &[0, 0, 0, timescale, 0, 0x55c4_0000])
            });
            handler(o, kind);
            boxed(o, b"minf", |o| {
                media_information(o, kind);
                boxed(o, b"stbl", |o| {
                    boxed(o, b"stsd", |o| {
                        put(o, &[0, 1]);
                        o.extend_from_slice(entry);
                    });
                    boxed(o, b"stts", |o| put(o, &[0, 0]));
                    boxed(o, b"stsc", |o| put(o, &[0, 0]));
                    boxed(o, b"stsz", |o| put(o, &[0, 0, 0]));
                    boxed(o, b"stco", |o| put(o, &[0, 0]));
                });
            });
        });
    });
}

/// One `moof` + `mdat` pair. `start` is the decode time of the first sample.
pub fn fragment(number: u32, start: i64, samples: &[Sample]) -> Vec<u8> {
    fragment_with_sound(number, start, samples, 0, &[])
}

/// The same with sound, which follows the video inside of `mdat`.
pub fn fragment_with_sound(
    number: u32,
    start: i64,
    samples: &[Sample],
    sound_start: i64,
    sound: &[Sample],
) -> Vec<u8> {
    let bytes = |list: &[Sample]| list.iter().map(|s| s.data.len()).sum::<usize>();
    let size = bytes(samples) + bytes(sound);
    let count = samples.len() + sound.len();
    let mut out = Vec::with_capacity(size + 256 + count * 16);
    // Where the places of the data belong, and how far behind the first they are.
    let mut places = Vec::with_capacity(2);
    boxed(&mut out, b"moof", |o| {
        boxed(o, b"mfhd", |o| put(o, &[0, number]));
        places.push((fragment_track(o, Kind::Video, start, samples), 0));
        if !sound.is_empty() {
            let at = fragment_track(o, Kind::Sound, sound_start, sound);
            places.push((at, bytes(samples)));
        }
    });
    let first = out.len() + 8;
    for (at, behind) in places {
        out[at..at + 4].copy_from_slice(&length(first + behind).to_be_bytes());
    }
    boxed(&mut out, b"mdat", |o| {
        for s in samples.iter().chain(sound) {
            o.extend_from_slice(&s.data);
        }
    });
    out
}

/// Returns the position of the number that says where the data begin.
fn fragment_track(out: &mut Vec<u8>, kind: Kind, start: i64, samples: &[Sample]) -> usize {
    let mut data_offset_at = 0;
    boxed(out, b"traf", |o| {
        boxed(o, b"tfhd", |o| put(o, &[0x0002_0000, kind.number()]));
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
    data_offset_at
}

/// A file header without the sound, for a file that will have none.
fn silent(header: &[u8]) -> Vec<u8> {
    fn copy(data: &[u8], out: &mut Vec<u8>) {
        let mut seen: Vec<&[u8]> = Vec::new();
        for (kind, body) in boxes(data) {
            // The first of each kind belongs to the video.
            if matches!(kind, b"trak" | b"trex") && seen.contains(&kind) {
                continue;
            }
            seen.push(kind);
            let Ok(name) = <&[u8; 4]>::try_from(kind) else {
                continue;
            };
            boxed(out, name, |o| match name {
                b"moov" | b"mvex" => copy(body, o),
                _ => o.extend_from_slice(body),
            });
        }
    }
    let mut out = Vec::with_capacity(header.len());
    copy(header, &mut out);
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
                let mut out = silent(&out);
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

/// Boxes one after another: name and content. Ends where the data make no sense.
pub(crate) fn boxes(mut data: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let len = usize::try_from(number(data, 0)?).ok()?;
        let found = (data.get(4..8)?, data.get(8..len)?);
        data = data.get(len..)?;
        Some(found)
    })
}

/// Content of the first box found by following `path`.
pub(crate) fn find<'a>(data: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
    let (kind, rest) = path.split_first()?;
    let (_, body) = boxes(data).find(|(name, _)| *name == kind.as_slice())?;
    if rest.is_empty() {
        Some(body)
    } else {
        find(body, rest)
    }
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
            sound: None,
        }
    }

    #[test]
    fn only_the_frame_rate_may_differ_in_one_file() {
        let with = |sps: &[u8], pps: &[u8]| {
            let mut entry = b"\0\0\0\x08avc1".to_vec();
            boxed(&mut entry, b"avcC", |out| {
                out.extend([1, sps[1], sps[2], sps[3], 0xff, 0xe1, 0, sps.len() as u8]);
                out.extend(sps);
                out.extend([1, 0, pps.len() as u8]);
                out.extend(pps);
            });
            StreamInfo { entry, ..info() }
        };
        // Of a real camera, with 24 and 26 bytes, and one with other numbers of frames
        // that a decoder has to keep.
        let slow = b"\x67\x4d\x00\x33\x8d\x8d\x40\x1e\x00\x21\xf4\xdc\x04\x04\x05\x00\x00\x0e\xa6\x00\x01\x5f\x90\x04";
        let fast = b"\x67\x4d\x00\x33\x8d\x8d\x40\x1e\x00\x21\xf4\xdc\x04\x04\x05\x00\x00\x03\x00\x00\x03\x00\x01\x5f\x90\x04";
        let other = b"\x67\x4d\x00\x33\x8a\x8a\x50\x1e\x00\x21\xf7\xfe\x00\x02\x00\x02\xd9\x00\x00\x03\x03\xe8\x00\x00\x5d\xc0\x04";
        let pps = b"\x68\xee\x3c\x80";
        let first = with(slow, pps);
        assert!(first.suits(&with(fast, pps)) && with(fast, pps).suits(&first));
        assert!(!first.suits(&with(other, pps)));
        assert!(!first.suits(&with(fast, b"\x68\xce\x3c\x80")));
        let mut small = with(fast, pps);
        small.width = 1920;
        assert!(!first.suits(&small));
        // What cannot be read is compared as a whole.
        let mut damaged = first.clone();
        damaged.entry.truncate(20);
        assert!(damaged.suits(&damaged.clone()) && !damaged.suits(&first));
        assert!(info().suits(&info()) && !info().suits(&first));
    }

    fn info_with_sound() -> StreamInfo {
        StreamInfo {
            sound: Some(Sound {
                entry: b"\0\0\0\x08mp4a".to_vec(),
                codec: "mp4a.40.2".into(),
            }),
            ..info()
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
    fn sound_changes_nothing_for_who_wants_the_video() {
        let head = header(&info_with_sound());
        let noise = Sample {
            duration: 5760,
            data: vec![3; 40],
            ..sample(true)
        };
        let pictures = [sample(true), sample(false)];
        let one = fragment_with_sound(1, 90_000, &pictures, 88_000, &[noise.clone(), noise]);
        let c = scan(&file(&[&head, &one])).unwrap().unwrap();
        assert_eq!((c.start, c.duration, c.key), (90_000, 12_000, true));
        assert_eq!(c.bytes, (head.len() + one.len()) as u64);
        assert_eq!(c.codec, "avc1.640033,mp4a.40.2");

        // Both kinds of data are where the tables say.
        let moof = find(&one, &[b"moof"]).unwrap();
        let places: Vec<_> = boxes(moof)
            .filter(|(name, _)| name == b"traf")
            .map(|(_, traf)| number(find(traf, &[b"trun"]).unwrap(), 8).unwrap() as usize)
            .collect();
        assert_eq!(places.len(), 2);
        assert_eq!(one[places[0]..places[1]], [7; 200]);
        assert_eq!(one[places[1]..], [3; 80]);

        // A single picture has no sound, and does not promise any.
        let picture = first_picture(&file(&[&head, &one])).unwrap().unwrap();
        assert!(picture.starts_with(&silent(&head)));
        let moov = find(&picture, &[b"moov"]).unwrap();
        assert_eq!(boxes(moov).filter(|(name, _)| name == b"trak").count(), 1);
        let mvex = find(moov, &[b"mvex"]).unwrap();
        assert_eq!(boxes(mvex).count(), 1);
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
