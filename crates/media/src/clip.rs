//! One ordinary MP4 file made of recorded segments.
//!
//! Recordings are fragmented, which many programs outside of browsers do not
//! like. Here all tables come first and the frames follow as they are on the
//! disk, so nothing is encoded again and nothing big is kept in memory.

use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;

use index::{Segment, TICKS_PER_S};

use crate::frames::{Run, Stored, parameters};
use crate::mp4::{self, KEY_FLAGS, Kind, box_at, boxed, boxes, find, length, number, put, read};

/// From 1904, where MP4 begins to count, to 1970.
const EPOCH_S: i64 = 2_082_844_800;
const TICKS_PER_MS: i64 = TICKS_PER_S / 1000;
/// A pause shorter than this is only a small inaccuracy of the clocks.
const PAUSE_MS: i64 = 200;
/// Pictures per second in fast motion.
const LAPSE_FPS: i64 = 30;

#[derive(Debug, Clone, Copy)]
struct Frame {
    /// Wall clock.
    ms: i64,
    /// In ticks.
    duration: u32,
    offset: i32,
    size: u32,
    key: bool,
}

/// Frames that follow each other in a file.
#[derive(Debug, Clone)]
struct Chunk {
    file: usize,
    at: u64,
    /// Which of the sample entries they need, counted from 0.
    entry: usize,
    frames: Vec<Frame>,
    /// Sound of about the same time.
    sound: Option<Box<Chunk>>,
}

impl Chunk {
    fn bytes(&self) -> u64 {
        self.frames.iter().map(|f| u64::from(f.size)).sum()
    }
}

/// Bytes to be copied from a file into the clip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub path: PathBuf,
    pub at: u64,
    pub len: u64,
}

#[derive(Debug)]
pub struct Clip {
    /// What comes before the copied bytes.
    pub header: Vec<u8>,
    pub sources: Vec<Source>,
    pub start_ms: i64,
    pub end_ms: i64,
    /// So much was recorded, but its files are gone or damaged.
    pub missing_ms: i64,
}

impl Clip {
    pub fn bytes(&self) -> u64 {
        self.header.len() as u64 + self.sources.iter().map(|s| s.len).sum::<u64>()
    }

    /// Takes the video from `from_ms` to `to_ms`. It begins a little earlier, at a
    /// keyframe. `None` if there is nothing to show. The segments are those of
    /// `Index::playable` and in order; a missing file is left out.
    pub fn cut(
        segments: &[(PathBuf, Segment)],
        from_ms: i64,
        to_ms: i64,
    ) -> io::Result<Option<Self>> {
        Self::cut_while(segments, from_ms, to_ms, || true)
    }

    /// Asks before each file whether to go on, and fails with `Interrupted` if not.
    pub fn cut_while(
        segments: &[(PathBuf, Segment)],
        from_ms: i64,
        to_ms: i64,
        go_on: impl FnMut() -> bool,
    ) -> io::Result<Option<Self>> {
        let (entries, mut chunks, missing_ms) = gather(segments, from_ms, to_ms, go_on)?;
        fill_pauses(chunks.iter_mut());
        fit_sound(&mut chunks);
        let clip = Self::of(segments, &entries, &chunks).filter(|c| c.end_ms > from_ms);
        Ok(clip.map(|clip| Self { missing_ms, ..clip }))
    }

    /// The same time in fast motion, made of whole pictures only. Nothing is
    /// encoded again, so a day takes no longer than reading it. `go_on` as above.
    pub fn lapse(
        segments: &[(PathBuf, Segment)],
        from_ms: i64,
        to_ms: i64,
        speed: u32,
        go_on: impl FnMut() -> bool,
    ) -> io::Result<Option<Self>> {
        let (entries, chunks, missing_ms) = gather(segments, from_ms, to_ms, go_on)?;
        let end = chunks.last().and_then(|c| c.frames.last()).map(end_of);
        let clip = Self::of(segments, &entries, &hurry(&chunks, speed));
        Ok(clip.zip(end).map(|(clip, end_ms)| Self {
            end_ms,
            missing_ms,
            ..clip
        }))
    }

    fn of(segments: &[(PathBuf, Segment)], entries: &[Entry], chunks: &[Chunk]) -> Option<Self> {
        let first = chunks.first()?.frames.first()?;
        let last = chunks.last()?.frames.last()?;
        let sources = in_order(chunks).filter_map(|c| {
            Some(Source {
                path: segments.get(c.file)?.0.clone(),
                at: c.at,
                len: c.bytes(),
            })
        });
        Some(Self {
            sources: sources.collect(),
            header: header(entries, chunks, first.ms),
            start_ms: first.ms,
            end_ms: end_of(last),
            missing_ms: 0,
        })
    }
}

/// Pictures and sound as they follow each other in the clip.
fn in_order(chunks: &[Chunk]) -> impl Iterator<Item = &Chunk> {
    chunks
        .iter()
        .flat_map(|c| std::iter::once(c).chain(c.sound.as_deref()))
}

/// Leaves out sound from before and after the pictures. Its pauses last as long
/// as they did.
fn fit_sound(chunks: &mut [Chunk]) {
    let first = chunks.first().and_then(|c| c.frames.first());
    let last = chunks.last().and_then(|c| c.frames.last());
    let Some((from, to)) = first.zip(last).map(|(f, l)| (f.ms, end_of(l))) else {
        return;
    };
    for chunk in chunks.iter_mut() {
        let Some(sound) = &mut chunk.sound else {
            continue;
        };
        let early = sound.frames.iter().take_while(|f| f.ms < from).count();
        skip(sound, early);
        let late = sound.frames.iter().position(|f| f.ms >= to);
        sound.frames.truncate(late.unwrap_or(usize::MAX));
        if sound.frames.is_empty() {
            chunk.sound = None;
        }
    }
    fill_pauses(chunks.iter_mut().filter_map(|c| c.sound.as_deref_mut()));
}

fn end_of(frame: &Frame) -> i64 {
    frame.ms + i64::from(frame.duration) / TICKS_PER_MS
}

/// Keyframes only, at most `LAPSE_FPS` of them for each second of the result.
fn hurry(chunks: &[Chunk], speed: u32) -> Vec<Chunk> {
    let speed = i64::from(speed.max(1));
    let between = speed * 1000 / LAPSE_FPS;
    let mut found: Vec<Chunk> = Vec::new();
    let mut before: Option<i64> = None;
    for chunk in chunks {
        let mut at = chunk.at;
        for frame in &chunk.frames {
            // Clocks may have been set back.
            let due = before.is_none_or(|b| !(0..between).contains(&(frame.ms - b)));
            if frame.key && due {
                before = Some(frame.ms);
                let duration = u32::try_from(TICKS_PER_S / LAPSE_FPS).unwrap_or(1);
                let frame = Frame {
                    offset: 0,
                    duration,
                    ..*frame
                };
                found.push(Chunk {
                    file: chunk.file,
                    at,
                    entry: chunk.entry,
                    frames: vec![frame],
                    sound: None,
                });
            }
            at += u64::from(frame.size);
        }
    }
    let starts: Vec<i64> = found.iter().map(|c| c.frames[0].ms).collect();
    for (chunk, pair) in found.iter_mut().zip(starts.windows(2)) {
        // Nobody wants to wait while nothing was recorded.
        let ticks = ((pair[1] - pair[0]) * TICKS_PER_MS / speed).clamp(1, TICKS_PER_S / 2);
        chunk.frames[0].duration = u32::try_from(ticks).unwrap_or(1);
    }
    found
}

/// All frames that are needed for this time, what is said about them, and how
/// much of the time is missing although it was recorded.
fn gather(
    segments: &[(PathBuf, Segment)],
    from_ms: i64,
    to_ms: i64,
    mut go_on: impl FnMut() -> bool,
) -> io::Result<(Vec<Entry>, Vec<Chunk>, i64)> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut chunks = Vec::new();
    let mut previous: Option<&Segment> = None;
    let mut missing_ms = 0;
    for (file, (path, segment)) in segments.iter().enumerate() {
        if !go_on() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let wanted_ms = segment.end_ms().min(to_ms) - segment.start_ms.max(from_ms);
        let opened = match File::open(path) {
            Ok(opened) => opened,
            // Deleted in the meantime because the disk was full.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                previous = None;
                missing_ms += wanted_ms.max(0);
                continue;
            }
            Err(e) => return Err(e),
        };
        let connected = previous.is_some_and(|p| p.continues_in(segment));
        // One bad place on the disk must not cost all the others.
        let Some(found) = frames(&opened, segment, file).unwrap_or(None) else {
            previous = None;
            missing_ms += wanted_ms.max(0);
            continue;
        };
        let mut place = |entry: Entry| {
            entries.iter().position(|e| *e == entry).unwrap_or_else(|| {
                entries.push(entry);
                entries.len() - 1
            })
        };
        let entry = place(found.entry);
        let sound = found.sound.map(place);
        // Without its beginning nothing can be decoded up to a keyframe.
        let mut waits = !connected;
        for mut chunk in found.chunks {
            chunk.entry = entry;
            match (sound, &mut chunk.sound) {
                (Some(entry), Some(chunk)) => chunk.entry = entry,
                _ => chunk.sound = None,
            }
            if waits {
                let Some(key) = chunk.frames.iter().position(|f| f.key) else {
                    continue;
                };
                skip(&mut chunk, key);
                waits = false;
            }
            chunks.push(chunk);
        }
        previous = (!waits).then_some(segment);
    }
    limit(&mut chunks, from_ms, to_ms);
    Ok((entries, chunks, missing_ms))
}

impl Run {
    /// What leads to the picture of this moment. The segments are those of
    /// `Index::playable`. `None` if nothing was recorded then.
    pub fn to(segments: &[(PathBuf, Segment)], ms: i64) -> io::Result<Option<Self>> {
        let (entries, chunks, _) = gather(segments, ms, ms + 1, || true)?;
        let entry = chunks.first().and_then(|c| entries.get(c.entry));
        let Some((h265, parameters)) = entry.and_then(|e| parameters(&e.bytes)) else {
            return Ok(None);
        };
        let mut frames = Vec::new();
        for chunk in &chunks {
            let Some((path, _)) = segments.get(chunk.file) else {
                continue;
            };
            let mut at = chunk.at;
            for frame in &chunk.frames {
                frames.push(Stored {
                    ms: frame.ms + i64::from(frame.offset) / TICKS_PER_MS,
                    path: path.clone(),
                    at,
                    size: frame.size,
                });
                at += u64::from(frame.size);
            }
        }
        // During a pause there is no picture.
        let last = chunks.last().and_then(|c| c.frames.last());
        let there = last.is_some_and(|f| {
            f.ms + i64::from(f.duration) / TICKS_PER_MS + PAUSE_MS > ms && f.ms <= ms
        });
        Ok(there.then_some(Self {
            h265,
            parameters,
            frames,
        }))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    kind: Kind,
    bytes: Vec<u8>,
    width: u32,
    height: u32,
}

struct Found {
    entry: Entry,
    sound: Option<Entry>,
    chunks: Vec<Chunk>,
}

fn skip(chunk: &mut Chunk, count: usize) {
    let gone = chunk.frames.drain(..count);
    chunk.at += gone.map(|f| u64::from(f.size)).sum::<u64>();
}

/// Everything a file holds. `None` if it is not one of ours.
fn frames(file: &File, segment: &Segment, number_of_file: usize) -> io::Result<Option<Found>> {
    let end = u64::try_from(segment.bytes).unwrap_or(0);
    let end = end.min(file.metadata()?.len());
    let mut entry = None;
    let mut sound = None;
    let mut chunks = Vec::new();
    let mut pending = None;
    let mut at = 0;
    while let Some(b) = box_at(file, at, end)? {
        match &b.kind {
            b"moov" => {
                let moov = read(file, &b)?.unwrap_or_default();
                entry = read_entry(&moov, Kind::Video);
                sound = read_entry(&moov, Kind::Sound);
            }
            b"moof" => {
                let moof = read(file, &b)?.unwrap_or_default();
                let noise = read_frames(&moof, Kind::Sound, segment);
                pending = read_frames(&moof, Kind::Video, segment).map(|f| (f, noise));
            }
            b"mdat" => {
                if let Some((frames, noise)) = pending.take() {
                    let chunk = |at, frames| Chunk {
                        file: number_of_file,
                        at,
                        entry: 0,
                        frames,
                        sound: None,
                    };
                    let mut chunk_of_video = chunk(b.body, frames);
                    let behind = b.body + chunk_of_video.bytes();
                    chunk_of_video.sound = noise
                        .map(|frames| Box::new(chunk(behind, frames)))
                        .filter(|s| behind + s.bytes() <= b.end);
                    let chunk = chunk_of_video;
                    // Never more than there is, whatever the table says.
                    if chunk.bytes() <= b.end - b.body {
                        chunks.push(chunk);
                    }
                }
            }
            _ => {}
        }
        at = b.end;
    }
    Ok(entry.map(|entry| Found {
        entry,
        sound,
        chunks,
    }))
}

/// The box of one track among several with the same name.
fn track<'a>(data: &'a [u8], name: &[u8; 4], kind: Kind) -> Option<&'a [u8]> {
    let place = usize::try_from(kind.number() - 1).ok()?;
    let all = boxes(data).filter(|(n, _)| n == name);
    all.map(|(_, content)| content).nth(place)
}

fn read_entry(moov: &[u8], kind: Kind) -> Option<Entry> {
    let trak = track(moov, b"trak", kind)?;
    let tkhd = find(trak, &[b"tkhd"])?;
    let table = [b"mdia", b"minf", b"stbl", b"stsd"];
    Some(Entry {
        kind,
        bytes: find(trak, &table)?.get(8..)?.to_vec(),
        width: number(tkhd, 76)?,
        height: number(tkhd, 80)?,
    })
}

fn read_frames(moof: &[u8], kind: Kind, segment: &Segment) -> Option<Vec<Frame>> {
    let traf = track(moof, b"traf", kind)?;
    let tfdt = find(traf, &[b"tfdt"])?;
    let mut ticks = i64::from_be_bytes(tfdt.get(4..12)?.try_into().ok()?);
    let trun = find(traf, &[b"trun"])?;
    let count = usize::try_from(number(trun, 4)?).ok()?;
    let entries = trun.get(12..)?;
    if count == 0 || entries.len() != count.checked_mul(16)? {
        return None;
    }
    let mut frames = Vec::with_capacity(count);
    for e in entries.as_chunks::<16>().0 {
        let duration = number(e, 0)?;
        frames.push(Frame {
            ms: segment.start_ms + (ticks - segment.media_start) / TICKS_PER_MS,
            duration,
            size: number(e, 4)?,
            key: number(e, 8)? == KEY_FLAGS,
            offset: i32::from_be_bytes(e.get(12..16)?.try_into().ok()?),
        });
        ticks += i64::from(duration);
    }
    Some(frames)
}

/// Leaves out what is before the last keyframe up to `from_ms`, and what begins
/// after `to_ms`.
fn limit(chunks: &mut Vec<Chunk>, from_ms: i64, to_ms: i64) {
    let mut begin = (0, 0);
    'all: for (i, chunk) in chunks.iter().enumerate() {
        for (j, frame) in chunk.frames.iter().enumerate() {
            if frame.ms > from_ms {
                break 'all;
            }
            if frame.key {
                begin = (i, j);
            }
        }
    }
    chunks.drain(..begin.0);
    if let Some(first) = chunks.first_mut() {
        skip(first, begin.1);
    }
    for chunk in chunks.iter_mut() {
        chunk.frames.retain(|f| f.ms < to_ms);
    }
    // Clocks may have been set back, so not only at the end.
    chunks.retain(|c| !c.frames.is_empty());
}

/// While nothing was recorded, the last picture stays, so that the clip runs as
/// fast as the time did.
fn fill_pauses<'a>(chunks: impl Iterator<Item = &'a mut Chunk>) {
    let mut before: Option<&mut Frame> = None;
    for chunk in chunks {
        let next = chunk.frames.first().map(|f| f.ms);
        if let (Some(last), Some(next)) = (before.take(), next) {
            let pause = next - last.ms - i64::from(last.duration) / TICKS_PER_MS;
            if pause > PAUSE_MS {
                let ticks = (next - last.ms).saturating_mul(TICKS_PER_MS);
                // More than 13 hours do not fit into the table.
                last.duration = u32::try_from(ticks).unwrap_or(u32::MAX);
            }
        }
        before = chunk.frames.last_mut();
    }
}

/// The same value several times in a row, as most tables want it.
fn runs<T: PartialEq + Copy>(values: impl Iterator<Item = T>) -> Vec<(u32, T)> {
    let mut list: Vec<(u32, T)> = Vec::new();
    for value in values {
        match list.last_mut() {
            Some((count, last)) if *last == value => *count += 1,
            _ => list.push((1, value)),
        }
    }
    list
}

fn header(entries: &[Entry], chunks: &[Chunk], start_ms: i64) -> Vec<u8> {
    // The tables are as long with the right places as without them.
    let size = tables(entries, chunks, start_ms, 0).len() as u64;
    let bytes: u64 = in_order(chunks).map(Chunk::bytes).sum();
    let mut out = tables(entries, chunks, start_ms, size + 16);
    // The long form, because a clip may have more than 4 GB.
    put(&mut out, &[1]);
    out.extend_from_slice(b"mdat");
    out.extend_from_slice(&(bytes + 16).to_be_bytes());
    out
}

/// Chunks of one track, with their places in the clip.
struct Track<'a> {
    kind: Kind,
    entries: Vec<&'a Entry>,
    /// The number is where the chunk begins.
    chunks: Vec<(u64, &'a Chunk)>,
    /// Which of its own entries each chunk needs.
    needs: Vec<usize>,
}

impl<'a> Track<'a> {
    fn new(kind: Kind, entries: &'a [Entry], chunks: &'a [Chunk], first_byte: u64) -> Self {
        let mut at = first_byte;
        let mut track = Self {
            kind,
            entries: entries.iter().filter(|e| e.kind == kind).collect(),
            chunks: Vec::new(),
            needs: Vec::new(),
        };
        for chunk in in_order(chunks) {
            if let Some(entry) = entries.get(chunk.entry).filter(|e| e.kind == kind) {
                track.chunks.push((at, chunk));
                let own = track.entries.iter().position(|e| *e == entry);
                track.needs.push(own.unwrap_or(0));
            }
            at += chunk.bytes();
        }
        track
    }

    fn frames(&self) -> impl Iterator<Item = &'a Frame> {
        self.chunks.iter().flat_map(|(_, c)| &c.frames)
    }

    fn ticks(&self) -> u64 {
        self.frames().map(|f| u64::from(f.duration)).sum()
    }
}

/// Whether a time needs the second version of a box, which has longer numbers. In
/// the first one the largest number means that nobody knows.
fn is_long(ticks: u64) -> bool {
    ticks >= u64::from(u32::MAX)
}

fn put_times(o: &mut Vec<u8>, long: bool, times: &[u64]) {
    for time in times {
        if long {
            o.extend_from_slice(&time.to_be_bytes());
        } else {
            put(o, &[u32::try_from(*time).unwrap_or(u32::MAX)]);
        }
    }
}

/// The first number of a box: its version, and flags.
fn version(long: bool, flags: u32) -> u32 {
    (u32::from(long) << 24) | flags
}

fn tables(entries: &[Entry], chunks: &[Chunk], start_ms: i64, first_byte: u64) -> Vec<u8> {
    let video = Track::new(Kind::Video, entries, chunks, first_byte);
    let sound = Track::new(Kind::Sound, entries, chunks, first_byte);
    let made = u64::try_from(start_ms / 1000 + EPOCH_S).unwrap_or(0);
    let timescale = u32::try_from(TICKS_PER_S).unwrap_or(0);

    let mut out = Vec::with_capacity(4096 + 8 * video.frames().count());
    boxed(&mut out, b"ftyp", |o| {
        o.extend_from_slice(b"isom\0\0\x02\0isomiso2mp41");
    });
    boxed(&mut out, b"moov", |o| {
        boxed(o, b"mvhd", |o| {
            let long = is_long(video.ticks());
            put(o, &[version(long, 0)]);
            put_times(o, long, &[made, made]);
            put(o, &[timescale]);
            put_times(o, long, &[video.ticks()]);
            put(o, &[0x0001_0000, 0x0100_0000, 0, 0]);
            put(o, &mp4::MATRIX);
            put(o, &[0, 0, 0, 0, 0, 0, 3]);
        });
        put_track(o, &video, made, 0);
        if let Some(first) = sound.frames().next() {
            let late = (first.ms - start_ms).max(0).saturating_mul(TICKS_PER_MS);
            put_track(o, &sound, made, u64::try_from(late).unwrap_or(0));
        }
    });
    out
}

/// `late` is how long after the beginning of the clip the track begins.
fn put_track(o: &mut Vec<u8>, track: &Track, made: u64, late: u64) {
    let timescale = u32::try_from(TICKS_PER_S).unwrap_or(0);
    let ticks = track.ticks();
    let whole = ticks.saturating_add(late);
    let long = is_long(whole);
    let width = track.entries.iter().map(|e| e.width).max().unwrap_or(0);
    let height = track.entries.iter().map(|e| e.height).max().unwrap_or(0);
    boxed(o, b"trak", |o| {
        boxed(o, b"tkhd", |o| {
            let (number, volume) = (track.kind.number(), track.kind.volume());
            put(o, &[version(long, 3)]);
            put_times(o, long, &[made, made]);
            put(o, &[number, 0]);
            put_times(o, long, &[whole]);
            put(o, &[0, 0, 0, volume]);
            put(o, &mp4::MATRIX);
            put(o, &[width, height]);
        });
        if late > 0 {
            boxed(o, b"edts", |o| {
                boxed(o, b"elst", |o| {
                    // Nothing for a while, then everything from the beginning.
                    put(o, &[version(long, 0), 2]);
                    put_times(o, long, &[late]);
                    put(o, if long { &[u32::MAX; 2] } else { &[u32::MAX] });
                    put(o, &[0x0001_0000]);
                    put_times(o, long, &[ticks, 0]);
                    put(o, &[0x0001_0000]);
                });
            });
        }
        boxed(o, b"mdia", |o| {
            boxed(o, b"mdhd", |o| {
                let long = is_long(ticks);
                put(o, &[version(long, 0)]);
                put_times(o, long, &[made, made]);
                put(o, &[timescale]);
                put_times(o, long, &[ticks]);
                put(o, &[0x55c4_0000]);
            });
            mp4::handler(o, track.kind);
            boxed(o, b"minf", |o| {
                mp4::media_information(o, track.kind);
                boxed(o, b"stbl", |o| frame_tables(o, track));
            });
        });
    });
}

fn frame_tables(o: &mut Vec<u8>, track: &Track) {
    let frames = || track.frames();
    boxed(o, b"stsd", |o| {
        put(o, &[0, length(track.entries.len())]);
        for e in &track.entries {
            o.extend_from_slice(&e.bytes);
        }
    });
    boxed(o, b"stts", |o| {
        let runs = runs(frames().map(|f| f.duration));
        put(o, &[0, length(runs.len())]);
        for (count, duration) in runs {
            put(o, &[count, duration]);
        }
    });
    if frames().any(|f| f.offset != 0) {
        boxed(o, b"ctts", |o| {
            let runs = runs(frames().map(|f| f.offset));
            // Version 1 allows negative ones.
            put(o, &[0x0100_0000, length(runs.len())]);
            for (count, offset) in runs {
                put(o, &[count]);
                o.extend_from_slice(&offset.to_be_bytes());
            }
        });
    }
    // Without the table a player may begin anywhere, as it can with sound.
    if track.kind == Kind::Video {
        boxed(o, b"stss", |o| {
            let keys: Vec<u32> = (1..)
                .zip(frames())
                .filter(|(_, f)| f.key)
                .map(|(i, _)| i)
                .collect();
            put(o, &[0, length(keys.len())]);
            put(o, &keys);
        });
    }
    boxed(o, b"stsc", |o| {
        let runs = runs(
            track
                .chunks
                .iter()
                .zip(&track.needs)
                .map(|((_, c), entry)| (length(c.frames.len()), *entry)),
        );
        put(o, &[0, length(runs.len())]);
        let mut first = 1;
        for (count, (frames, entry)) in runs {
            put(o, &[first, frames, length(entry + 1)]);
            first += count;
        }
    });
    boxed(o, b"stsz", |o| {
        put(o, &[0, 0, length(frames().count())]);
        for f in frames() {
            put(o, &[f.size]);
        }
    });
    boxed(o, b"co64", |o| {
        put(o, &[0, length(track.chunks.len())]);
        for (at, _) in &track.chunks {
            o.extend_from_slice(&at.to_be_bytes());
        }
    });
}

impl Source {
    /// Reads the next bytes, at most as many as fit into `buffer`. `done` have
    /// been read already.
    pub fn read(&self, file: &File, done: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let left = usize::try_from(self.len.saturating_sub(done)).unwrap_or(usize::MAX);
        let most = buffer.len().min(left);
        let n = file.read_at(&mut buffer[..most], self.at + done)?;
        if n == 0 && most > 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::mp4::{Sample, StreamInfo, fragment};

    const FRAME: u32 = 9000;

    /// 10 pictures per second, a keyframe every second. Each frame has another
    /// size and content.
    fn segment(
        dir: &Path,
        start_ms: i64,
        media_start: i64,
        seconds: i64,
        codec: &[u8],
    ) -> (PathBuf, Segment) {
        let entry = [
            &length(codec.len() + 8).to_be_bytes(),
            b"avc1".as_slice(),
            codec,
        ]
        .concat();
        let info = StreamInfo {
            entry,
            codec: "avc1.640033".into(),
            width: 640,
            height: 480,
            sound: None,
        };
        let mut data = mp4::header(&info);
        let init_len = data.len() as i64;
        for second in 0..seconds {
            let samples: Vec<_> = (0..10)
                .map(|i| Sample {
                    duration: FRAME,
                    offset: 0,
                    key: i == 0,
                    data: vec![(second * 10 + i) as u8; 20 + i as usize],
                })
                .collect();
            let start = media_start + second * TICKS_PER_S;
            data.extend(fragment(second as u32 + 1, start, &samples));
        }
        let path = dir.join(format!("{start_ms}.mp4"));
        std::fs::write(&path, &data).unwrap();
        let segment = Segment {
            start_ms,
            duration_ms: seconds * 1000,
            media_start,
            media_duration: seconds * TICKS_PER_S,
            bytes: data.len() as i64,
            init_len,
            key: true,
            codec: info.codec,
            width: 640,
            height: 480,
            ..Segment::default()
        };
        (path, segment)
    }

    fn whole(clip: &Clip) -> Vec<u8> {
        let mut out = clip.header.clone();
        for s in &clip.sources {
            let file = File::open(&s.path).unwrap();
            let (mut done, mut buffer) = (0, [0; 7]);
            while done < s.len {
                let n = s.read(&file, done, &mut buffer).unwrap();
                out.extend_from_slice(&buffer[..n]);
                done += n as u64;
            }
        }
        out
    }

    fn table<'a>(file: &'a [u8], name: &'a [u8; 4]) -> &'a [u8] {
        let path = [b"moov", b"trak", b"mdia", b"minf", b"stbl", name];
        find(file, &path).unwrap()
    }

    fn numbers(data: &[u8]) -> Vec<u32> {
        let (all, rest) = data.as_chunks::<4>();
        assert!(rest.is_empty());
        all.iter().map(|b| u32::from_be_bytes(*b)).collect()
    }

    /// First byte of every frame, found through the tables like a player does.
    fn contents(file: &[u8]) -> Vec<u8> {
        let sizes = &numbers(table(file, b"stsz"))[3..];
        let chunks = &table(file, b"co64")[8..];
        let chunks = chunks
            .as_chunks::<8>()
            .0
            .iter()
            .map(|b| u64::from_be_bytes(*b));
        let per = numbers(table(file, b"stsc"));
        let per = per[2..].as_chunks::<3>().0;
        let mut sizes = sizes.iter();
        let mut found = Vec::new();
        for (i, start) in (1..).zip(chunks) {
            let count = per.iter().rfind(|p| p[0] <= i).unwrap()[1];
            let mut at = start as usize;
            for size in sizes.by_ref().take(count as usize) {
                let frame = &file[at..at + *size as usize];
                assert!(frame.iter().all(|b| *b == frame[0]), "one whole frame");
                found.push(frame[0]);
                at += *size as usize;
            }
        }
        assert_eq!(sizes.next(), None);
        found
    }

    #[test]
    fn a_clip_begins_at_a_keyframe_and_ends_in_time() {
        let dir = tempfile::tempdir().unwrap();
        let t = 1_700_000_000_000;
        let list = [
            segment(dir.path(), t, 90_000, 3, b"a"),
            segment(dir.path(), t + 3000, 90_000 * 4, 3, b"a"),
        ];
        let clip = Clip::cut(&list, t + 1500, t + 3450).unwrap().unwrap();
        assert_eq!((clip.start_ms, clip.end_ms), (t + 1000, t + 3500));
        let file = whole(&clip);
        assert_eq!(file.len() as u64, clip.bytes());
        let expected: Vec<u8> = (10..30).chain(0..5).collect();
        assert_eq!(contents(&file), expected);
        assert_eq!(numbers(table(&file, b"stss")), [0, 3, 1, 11, 21]);
        assert_eq!(numbers(table(&file, b"stts")), [0, 1, 25, FRAME]);
        assert_eq!(
            numbers(&table(&file, b"stsd")[..8]),
            [0, 1],
            "one kind of video"
        );
        let mvhd = numbers(find(&file, &[b"moov", b"mvhd"]).unwrap());
        assert_eq!(i64::from(mvhd[1]) - EPOCH_S, (t + 1000) / 1000);
        assert_eq!(mvhd[4], 25 * FRAME);
    }

    #[test]
    fn nothing_more_is_read_when_nobody_wants_it() {
        let dir = tempfile::tempdir().unwrap();
        let list = [0, 1, 2, 3].map(|i| segment(dir.path(), i * 1000, i * 90_000, 1, b"a"));
        let mut asked = 0;
        let mut go_on = || {
            asked += 1;
            asked < 3
        };
        let stopped = Clip::cut_while(&list, 0, 4000, &mut go_on).unwrap_err();
        assert_eq!(stopped.kind(), io::ErrorKind::Interrupted);
        assert_eq!(asked, 3);
    }

    #[test]
    fn a_lapse_shows_only_whole_pictures_and_no_pauses() {
        let dir = tempfile::tempdir().unwrap();
        let list = [
            segment(dir.path(), 0, 90_000, 60, b"a"),
            segment(dir.path(), 60_000, 90_000 * 61, 60, b"a"),
            segment(dir.path(), 3_600_000, 0, 60, b"a"),
        ];
        // 90 times faster, a picture for every 3 seconds.
        let clip = Clip::lapse(&list, 0, 4_000_000, 90, || true)
            .unwrap()
            .unwrap();
        assert_eq!((clip.start_ms, clip.end_ms), (0, 3_660_000));
        let file = whole(&clip);
        assert_eq!(file.len() as u64, clip.bytes());
        let shown = contents(&file);
        assert_eq!(shown.len(), 60);
        assert_eq!(shown[..3], [0, 30, 60]);
        assert_eq!(numbers(table(&file, b"stss")).len(), 62);
        assert_eq!(
            numbers(table(&file, b"stts")),
            [0, 3, 39, 3000, 1, 45_000, 20, 3000],
            "half a second instead of the hour without video"
        );
    }

    #[test]
    fn a_pause_takes_as_long_as_it_did() {
        let dir = tempfile::tempdir().unwrap();
        // The camera came back after 7 seconds, with other settings.
        let list = [
            segment(dir.path(), 1000, 90_000, 1, b"a"),
            segment(dir.path(), 9000, 0, 1, b"bb"),
        ];
        let clip = Clip::cut(&list, 0, 100_000).unwrap().unwrap();
        assert_eq!((clip.start_ms, clip.end_ms), (1000, 10_000));
        let file = whole(&clip);
        assert_eq!(contents(&file).len(), 20);
        let pause = 71 * FRAME;
        assert_eq!(
            numbers(table(&file, b"stts")),
            [0, 3, 9, FRAME, 1, pause, 10, FRAME]
        );
        assert_eq!(numbers(table(&file, b"stsc")), [0, 2, 1, 10, 1, 2, 10, 2]);
    }

    #[test]
    fn missing_and_damaged_files_are_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let list = [
            segment(dir.path(), 1000, 90_000, 1, b"a"),
            segment(dir.path(), 2000, 180_000, 1, b"a"),
            segment(dir.path(), 3000, 270_000, 1, b"a"),
        ];
        std::fs::remove_file(&list[0].0).unwrap();
        std::fs::write(&list[2].0, b"nonsense").unwrap();
        let clip = Clip::cut(&list, 0, 100_000).unwrap().unwrap();
        assert_eq!((clip.start_ms, clip.end_ms), (2000, 3000));
        let gone = list[0].1.duration_ms + list[2].1.duration_ms;
        assert_eq!(clip.missing_ms, gone);
        assert!(gone > 0);
        assert!(Clip::cut(&list, 50_000, 60_000).unwrap().is_none());
        assert!(Clip::cut(&[], 0, 1).unwrap().is_none());
        std::fs::write(&list[1].0, []).unwrap();
        assert!(Clip::cut(&list, 0, 100_000).unwrap().is_none());
        // Cut anywhere, it is an answer or nothing, never a crash.
        let good = std::fs::read(segment(dir.path(), 5000, 0, 1, b"a").0).unwrap();
        for n in (0..good.len()).step_by(7) {
            std::fs::write(&list[1].0, &good[..n]).unwrap();
            let _ = Clip::cut(&list, 0, 100_000).unwrap();
        }
    }

    #[test]
    fn a_file_that_cannot_be_read_does_not_cost_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let list = [
            segment(dir.path(), 1000, 90_000, 1, b"a"),
            segment(dir.path(), 2000, 180_000, 1, b"a"),
            segment(dir.path(), 3000, 270_000, 1, b"a"),
        ];
        // It can be opened, but reading fails, as from a bad place on the disk.
        std::fs::remove_file(&list[1].0).unwrap();
        std::fs::create_dir(&list[1].0).unwrap();
        let clip = Clip::cut(&list, 0, 100_000).unwrap().unwrap();
        assert_eq!((clip.start_ms, clip.end_ms), (1000, 4000));
        assert_eq!(clip.missing_ms, 1000);
    }

    #[test]
    fn a_run_leads_from_a_keyframe_to_the_moment() {
        let dir = tempfile::tempdir().unwrap();
        let avc = [1, 77, 0, 51, 0xFF, 0xE1, 0, 1, 0x67, 1, 0, 1, 0x68];
        let codec = [&[0; 78][..], &21_u32.to_be_bytes(), b"avcC", &avc].concat();
        let list = [
            segment(dir.path(), 1000, 90_000, 2, &codec),
            segment(dir.path(), 3000, 270_000, 2, &codec),
        ];
        let run = Run::to(&list, 4250).unwrap().unwrap();
        assert!(!run.h265);
        assert_eq!(run.parameters, [0, 0, 0, 1, 0x67, 0, 0, 0, 1, 0x68]);
        let times: Vec<_> = run.frames.iter().map(|f| f.ms).collect();
        assert_eq!(times, [4000, 4100, 4200]);
        let last = &run.frames[2];
        let mut data = vec![0; last.size as usize];
        File::open(&last.path)
            .unwrap()
            .read_exact_at(&mut data, last.at)
            .unwrap();
        assert_eq!(data, [12; 22], "the third frame of the second");
        assert!(last.read().is_err(), "its content is no video");
        assert_eq!(Run::to(&list, 9000).unwrap(), None, "after the end");
        assert_eq!(Run::to(&list, 500).unwrap(), None, "before the beginning");
        assert_eq!(Run::to(&[], 500).unwrap(), None);
    }

    /// The same with one piece of sound for each second.
    fn with_sound(dir: &Path, start_ms: i64) -> (PathBuf, Segment) {
        let (path, silent) = segment(dir, start_ms, 90_000, 1, b"a");
        let info = StreamInfo {
            entry: b"\0\0\0\x09avc1a".to_vec(),
            codec: silent.codec.clone(),
            width: 640,
            height: 480,
            sound: Some(mp4::Sound {
                entry: b"\0\0\0\x08mp4a".to_vec(),
                codec: "mp4a.40.2".into(),
            }),
        };
        let sample = |byte| Sample {
            duration: TICKS_PER_S as u32,
            offset: 0,
            key: true,
            data: vec![byte; 30],
        };
        let mut data = mp4::header(&info);
        let init_len = data.len() as i64;
        let (video, sound) = ([sample(1)], [sample(2)]);
        let both = mp4::fragment_with_sound(1, 90_000, &video, 90_000, &sound);
        data.extend(both);
        std::fs::write(&path, &data).unwrap();
        let bytes = data.len() as i64;
        let segment = Segment {
            bytes,
            init_len,
            ..silent
        };
        (path, segment)
    }

    #[test]
    fn a_clip_may_last_a_whole_day() {
        const HOUR: i64 = 3_600_000;
        let dir = tempfile::tempdir().unwrap();
        // Somebody switched the sound on in the afternoon.
        let list = [
            segment(dir.path(), 0, 90_000, 1, b"a"),
            segment(dir.path(), 10 * HOUR, 90_000, 1, b"a"),
            with_sound(dir.path(), 20 * HOUR),
        ];
        let clip = Clip::cut(&list, 0, 24 * HOUR).unwrap().unwrap();
        let file = whole(&clip);
        assert_eq!(file.len() as u64, clip.bytes());
        let ticks = (20 * HOUR + 1000) * TICKS_PER_MS;
        // The second version of these boxes, with long numbers.
        let long = |data: &[u8], at: usize| {
            assert_eq!(data[0], 1);
            i64::from_be_bytes(data[at..at + 8].try_into().unwrap())
        };
        let moov = find(&file, &[b"moov"]).unwrap();
        assert_eq!(long(find(moov, &[b"mvhd"]).unwrap(), 24), ticks);
        for kind in [Kind::Video, Kind::Sound] {
            let trak = track(moov, b"trak", kind).unwrap();
            assert_eq!(long(find(trak, &[b"tkhd"]).unwrap(), 28), ticks);
        }
        let video = track(moov, b"trak", Kind::Video).unwrap();
        assert_eq!(long(find(video, &[b"mdia", b"mdhd"]).unwrap(), 24), ticks);
        let sound = track(moov, b"trak", Kind::Sound).unwrap();
        let late = find(sound, &[b"edts", b"elst"]).unwrap();
        assert_eq!(long(late, 8), 20 * HOUR * TICKS_PER_MS);
        assert_eq!(late[16..24], [0xFF; 8], "nothing until then");
        assert_eq!(late.len(), 8 + 2 * 20);
        // A single pause that is longer than the table can say.
        let list = [
            segment(dir.path(), 0, 90_000, 1, b"a"),
            segment(dir.path(), 14 * HOUR, 90_000, 1, b"a"),
        ];
        let clip = Clip::cut(&list, 0, 24 * HOUR).unwrap().unwrap();
        let stts = numbers(table(&clip.header, b"stts"));
        assert_eq!(stts, [0, 3, 9, FRAME, 1, u32::MAX, 10, FRAME]);
    }
}
