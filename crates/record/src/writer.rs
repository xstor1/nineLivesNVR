//! Writes the frames of one camera into segments.
//!
//! Runs in its own thread. When the disk refuses to write, the thread keeps
//! trying and frames wait in the queue in front of it. Nothing is dropped here.

use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::sync::Arc;
use std::time::Duration;

use index::{MAX_SEGMENT_MS, Segment, TICKS_PER_S};
use receive::{Arrival, JUMP_MS, Timeline, to_ms};
use tokio::sync::{OwnedSemaphorePermit, mpsc};
use tracing::{error, warn};

use crate::shared::{CameraState, Shared, lock};
use crate::sound::{Noise, Track};
use media::mp4::{self, Sample, StreamInfo};

/// Files stay within this time as long as the camera sends enough keyframes.
const SEGMENT_MS: i64 = 10_000;
const FRAGMENT_TICKS: i64 = TICKS_PER_S;
const FRAGMENT_BYTES: usize = 8 << 20;
/// If less than a second of video comes in this time, the timestamps are wrong.
/// It is written nevertheless.
const STANDSTILL_MS: i64 = 5000;
const RETRY: Duration = Duration::from_secs(1);
/// After this many failures a new file is tried; the old one may be the problem.
const RETRIES_PER_FILE: u32 = 5;
/// While shutting down, a broken disk must not block forever.
const RETRIES_AT_STOP: u32 = 5;

pub struct Frame {
    pub arrival: Arrival,
    pub key: bool,
    pub lost_packets: u16,
    pub data: Vec<u8>,
    /// Set on the first frame and whenever the stream changes.
    pub info: Option<Arc<StreamInfo>>,
    /// Space taken in the queue, released when the writer takes the frame over.
    pub space: Option<OwnedSemaphorePermit>,
}

pub enum Message {
    Frame(Frame),
    Sound(Noise),
    /// The connection ended.
    End,
}

struct Pending {
    decode: i64,
    display: i64,
    key: bool,
    data: Vec<u8>,
}

/// The file being written.
struct Open {
    file: Arc<File>,
    segment: Segment,
}

pub struct Writer {
    shared: Arc<Shared>,
    camera: Arc<CameraState>,
    info: Option<Arc<StreamInfo>>,
    timeline: Option<Timeline>,
    open: Option<Open>,
    /// Finished files of a run so new that their times may still change.
    recent: Vec<Segment>,
    /// End of the previous run.
    last_end_ms: Option<i64>,
    /// Complete samples of the current fragment.
    samples: Vec<Sample>,
    samples_start: i64,
    samples_bytes: usize,
    /// The last frame; its duration is known only when the next one arrives.
    pending: Option<Pending>,
    last_duration: i64,
    last_key: Option<i64>,
    key_distance: i64,
    fragments: u32,
    lost_packets: i64,
    /// Packets were lost at this media time and no keyframe came since then.
    broken_since: Option<i64>,
    /// Such a time that is over, but not written yet.
    broken: Option<(i64, i64)>,
    sound: Track,
    /// Times of a clock that nobody sets, for cameras whose own one stands still:
    /// now, and when the current fragment and segment began.
    now_ms: i64,
    fragment_ms: i64,
    segment_ms: i64,
    /// The disk did not work while shutting down, so there is no more waiting for it.
    gave_up: bool,
}

impl Writer {
    pub fn new(shared: Arc<Shared>, camera: Arc<CameraState>) -> Self {
        Self {
            shared,
            camera,
            info: None,
            timeline: None,
            open: None,
            recent: Vec::new(),
            last_end_ms: None,
            samples: Vec::new(),
            samples_start: 0,
            samples_bytes: 0,
            pending: None,
            last_duration: TICKS_PER_S / 25,
            last_key: None,
            key_distance: 0,
            fragments: 0,
            lost_packets: 0,
            broken_since: None,
            broken: None,
            sound: Track::default(),
            now_ms: 0,
            fragment_ms: 0,
            segment_ms: 0,
            gave_up: false,
        }
    }

    pub fn run(mut self, mut queue: mpsc::Receiver<Message>) {
        while let Some(message) = queue.blocking_recv() {
            match message {
                Message::Frame(frame) => self.frame(frame),
                Message::Sound(noise) => self.sound(noise),
                Message::End => self.end_run(),
            }
        }
        self.end_run();
    }

    pub fn sound(&mut self, mut noise: Noise) {
        drop(noise.space.take());
        let wanted = self.info.as_ref().is_some_and(|i| i.sound.is_some());
        if let Some(timeline) = self.timeline.as_ref().filter(|_| wanted) {
            let said = noise.picture.map(|pts| timeline.media(pts));
            self.sound.add(noise, timeline.position(), said);
        }
    }

    pub fn frame(&mut self, mut frame: Frame) {
        drop(frame.space.take());
        self.now_ms = frame.arrival.mono_ms;
        if let Some(info) = frame.info.take()
            && !self.info.as_ref().is_some_and(|i| i.suits(&info))
        {
            self.end_run();
            self.info = Some(info);
        }
        if self
            .timeline
            .as_ref()
            .is_some_and(|t| t.broken_by(frame.arrival))
        {
            warn!(camera = %self.camera.name, "the camera's clock jumped");
            self.end_run();
        }

        let timeline = self
            .timeline
            .get_or_insert_with(|| Timeline::start(frame.arrival));
        let (decode, display) = timeline.add(frame.arrival);
        let lost = i64::from(std::mem::take(&mut frame.lost_packets));
        if lost > 0 {
            // They were sent after the last picture, which stands still from there on.
            self.lost_packets += lost;
            let last = self.pending.as_ref().map_or(decode, |p| p.decode);
            self.broken_since.get_or_insert(last);
        }
        if frame.key
            && let Some(since) = self.broken_since.take()
        {
            self.broken = Some(joined(self.broken, (since, decode)));
        }
        self.complete_pending(decode);

        let started = self.segment_start();
        if let Some(start) = started
            && (frame.key && self.starts_blind()
                || self.should_split(to_ms(decode - start), frame.key))
        {
            self.close_segment();
            let continues = self.timeline.as_mut().is_none_or(Timeline::correct);
            if !continues && frame.key {
                // The wall clock moved: begin again with this frame at zero.
                self.end_run();
                self.frame(frame);
                return;
            }
        }
        if frame.key {
            if let Some(last) = self.last_key {
                self.key_distance = decode - last;
            }
            self.last_key = Some(decode);
        }
        if self.segment_start().is_none() {
            self.segment_ms = self.now_ms;
        }
        if self.samples.is_empty() {
            self.samples_start = decode;
            self.fragment_ms = self.now_ms;
        }
        self.pending = Some(Pending {
            decode,
            display,
            key: frame.key,
            data: frame.data,
        });
    }

    /// Media time at which the current segment began.
    fn segment_start(&self) -> Option<i64> {
        match &self.open {
            Some(open) => Some(open.segment.media_start),
            None if self.samples.is_empty() => None,
            None => Some(self.samples_start),
        }
    }

    /// Whether the current segment begins with frames that nobody can decode. What
    /// follows would be lost for viewers if it stayed in the same file.
    fn starts_blind(&self) -> bool {
        match (&self.open, self.samples.first()) {
            (Some(open), _) => !open.segment.key,
            (None, Some(first)) => !first.key,
            (None, None) => false,
        }
    }

    /// `age_ms` is the length of the segment before the current frame.
    fn should_split(&self, age_ms: i64, key: bool) -> bool {
        age_ms >= MAX_SEGMENT_MS
            || self.now_ms - self.segment_ms >= MAX_SEGMENT_MS + STANDSTILL_MS
            || (key && age_ms + to_ms(self.key_distance) > SEGMENT_MS)
    }

    fn complete_pending(&mut self, next_decode: i64) {
        let Some(p) = self.pending.take() else { return };
        self.last_duration = next_decode - p.decode;
        self.samples_bytes += p.data.len();
        self.samples.push(Sample {
            duration: u32::try_from(self.last_duration).unwrap_or(0),
            offset: i32::try_from(p.display - p.decode).unwrap_or(0),
            key: p.key,
            data: p.data,
        });
        if next_decode - self.samples_start >= FRAGMENT_TICKS
            || self.samples_bytes >= FRAGMENT_BYTES
            || self.now_ms - self.fragment_ms >= STANDSTILL_MS
        {
            self.flush();
        }
    }

    /// Ends the run of connected frames, for example after a lost connection.
    fn end_run(&mut self) {
        if let Some(p) = &self.pending {
            // Nothing follows, so assume the frame is as long as the last one,
            // but do not turn a long pause into video.
            let next = p.decode + self.last_duration.clamp(1, TICKS_PER_S);
            self.complete_pending(next);
        }
        self.close_segment();
        if let Some(timeline) = self.timeline.take() {
            self.last_end_ms = Some(timeline.wall_ms(self.samples_start));
        }
        self.recent.clear();
        self.sound = Track::default();
        (self.broken_since, self.broken) = (None, None);
        self.last_key = None;
        self.key_distance = 0;
    }

    fn close_segment(&mut self) {
        self.flush();
        if let Some(mut open) = self.open.take() {
            lock(&self.shared.open_files).remove(&self.camera.name);
            open.segment.done = true;
            // A failed write may have left something behind the last fragment.
            let bytes = u64::try_from(open.segment.bytes).unwrap_or(0);
            if let Err(e) = open.file.set_len(bytes) {
                warn!(camera = %self.camera.name, "cannot trim a segment: {e}");
            }
            self.shared.closed(open.file);
            self.finish(open.segment);
        }
        self.fragments = 0;
    }

    fn finish(&mut self, segment: Segment) {
        self.shared.change(segment.clone());
        if self.timeline.as_ref().is_some_and(Timeline::is_new) {
            self.recent.push(segment);
        }
    }

    /// Video that was held up arrives faster than it was taken. Once that shows,
    /// everything since the start of the run gets its true time.
    fn correct_start(&mut self) {
        let Some(timeline) = &mut self.timeline else {
            return;
        };
        if !timeline.is_new() {
            self.recent.clear();
            return;
        }
        let Some(late) = timeline.late_start() else {
            return;
        };
        let start = timeline.wall_ms(0) - late;
        if self.last_end_ms.is_some_and(|end| start < end - JUMP_MS) {
            // Older video covers that time, so it is the camera's clock that is
            // ahead. The next file begins a new timeline.
            timeline.settle();
            return;
        }
        timeline.move_back(late);
        let open = self.open.iter_mut().map(|o| &mut o.segment);
        for segment in self.recent.iter_mut().chain(open) {
            if let Err(e) = move_back(&self.shared, segment, late) {
                warn!(camera = %self.camera.name, "cannot correct the time of a segment: {e}");
            }
        }
    }

    /// Writes the collected samples, trying again until it works.
    fn flush(&mut self) {
        self.correct_start();
        if self.samples.is_empty() {
            return;
        }
        let samples = std::mem::take(&mut self.samples);
        self.samples_bytes = 0;
        let duration: i64 = samples.iter().map(|s| i64::from(s.duration)).sum();
        self.fragments += 1;
        let sound = std::mem::take(&mut self.sound.samples);
        let data = mp4::fragment_with_sound(
            self.fragments,
            self.samples_start,
            &samples,
            self.sound.start,
            &sound,
        );
        let mut failures = 0;
        while let Err(e) = self.store(&data, duration, samples[0].key) {
            failures += 1;
            self.shared.wrote(false);
            self.camera.update(|s| {
                s.write_errors += 1;
                s.error = Some(format!("cannot write the recording: {e}"));
            });
            if failures == 1 {
                error!(camera = %self.camera.name, "cannot write, trying again: {e}");
            }
            if self.shared.stopping() && (self.gave_up || failures >= RETRIES_AT_STOP) {
                self.gave_up = true;
                error!(camera = %self.camera.name, "{duration} ticks of video were not written");
                break;
            }
            if failures % RETRIES_PER_FILE == 0
                && let Some(mut open) = self.open.take()
            {
                open.segment.done = true;
                self.shared.closed(open.file);
                self.finish(open.segment);
            }
            self.shared.need_space.raise();
            std::thread::sleep(RETRY);
        }
        if failures > 0 {
            self.camera.update(|s| s.error = None);
        }
        self.samples_start += duration;
    }

    fn store(&mut self, data: &[u8], duration: i64, key: bool) -> io::Result<()> {
        if self.open.is_none() {
            self.open = Some(self.create(key)?);
        }
        let Some(open) = &mut self.open else {
            return Ok(());
        };
        let end = u64::try_from(open.segment.bytes).unwrap_or(0);
        open.file.write_all_at(data, end)?;
        let s = &mut open.segment;
        s.bytes += i64::try_from(data.len()).unwrap_or(0);
        s.media_duration += duration;
        s.duration_ms = to_ms(s.media_duration);
        s.lost_packets += std::mem::take(&mut self.lost_packets);
        let end = s.media_start + s.media_duration;
        let goes_on = self.broken_since.map(|since| (since, end));
        for (from, to) in self.broken.take().into_iter().chain(goes_on) {
            // It may have begun or ended in another file.
            let (from, to) = (from.max(s.media_start), to.min(end));
            if from < to {
                let place = |t| to_ms(t - s.media_start);
                s.damage = Some(joined(s.damage, (place(from), place(to))));
            }
        }
        if s.lost_packets > 0 {
            s.damage.get_or_insert((0, 0));
        }
        self.shared.change(s.clone());
        self.shared.wrote(true);
        self.camera.update(|c| c.bytes += data.len() as u64);
        Ok(())
    }

    fn create(&self, key: bool) -> io::Result<Open> {
        let (Some(info), Some(timeline)) = (&self.info, &self.timeline) else {
            return Err(io::Error::other("the stream has no parameters"));
        };
        self.shared.check_disk()?;
        let mut start_ms = timeline.wall_ms(self.samples_start);
        let (path, file) = loop {
            let path = index::path(&self.shared.root, &self.camera.name, start_ms);
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            self.shared.own(path.clone());
            match File::options()
                .write(true)
                .read(true)
                .create_new(true)
                .open(&path)
            {
                Ok(file) => break (path, file),
                // The clock went back. Never overwrite, move by a millisecond.
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => start_ms += 1,
                Err(e) => {
                    self.shared.disown(&path);
                    return Err(e);
                }
            }
        };
        let header = mp4::header(info);
        if let Err(e) = file.write_all_at(&header, 0) {
            let _ = std::fs::remove_file(&path);
            self.shared.disown(&path);
            return Err(e);
        }
        let file = Arc::new(file);
        lock(&self.shared.open_files).insert(self.camera.name.clone(), file.clone());
        let bytes = i64::try_from(header.len()).unwrap_or(0);
        Ok(Open {
            file,
            segment: Segment {
                camera: self.camera.name.clone(),
                start_ms,
                media_start: self.samples_start,
                bytes,
                init_len: bytes,
                key,
                codec: info.codecs(),
                width: i64::from(info.width),
                height: i64::from(info.height),
                ..Segment::default()
            },
        })
    }
}

/// The shortest time that contains both. An empty one does not count.
fn joined(a: Option<(i64, i64)>, b: (i64, i64)) -> (i64, i64) {
    a.filter(|a| a.0 < a.1)
        .map_or(b, |a| (a.0.min(b.0), a.1.max(b.1)))
}

/// Gives a segment an earlier start. The time is a part of the file name, so that
/// the index can be rebuilt.
fn move_back(shared: &Shared, segment: &mut Segment, ms: i64) -> io::Result<()> {
    let old = segment.clone();
    let mut new = segment.clone();
    new.start_ms -= ms;
    // Only this thread makes files for the camera, so nothing can get in between.
    while new.path(&shared.root).try_exists()? {
        new.start_ms += 1;
    }
    let path = new.path(&shared.root);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    shared.own(old.path(&shared.root));
    shared.own(path.clone());
    if let Err(e) = std::fs::rename(old.path(&shared.root), &path) {
        shared.disown(&path);
        return Err(e);
    }
    shared.replace(old, new.clone());
    *segment = new;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::time::Instant;

    use super::*;

    pub(crate) fn info() -> StreamInfo {
        StreamInfo {
            entry: b"\0\0\0\x08avc1".to_vec(),
            codec: "avc1.640033".into(),
            width: 3840,
            height: 2160,
            sound: None,
        }
    }

    struct Fixture {
        dir: tempfile::TempDir,
        shared: Arc<Shared>,
        writer: Writer,
        wall_ms: i64,
        mono_ms: i64,
        pts_ms: i64,
        first: bool,
    }

    /// Whole seconds, so that hours and files are predictable.
    const T0: i64 = 1_700_000_000_000;

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let camera = Arc::new(CameraState::new("cam"));
            let shared = Arc::new(Shared::plain(dir.path()));
            lock(&shared.cameras).push(camera.clone());
            Self {
                writer: Writer::new(shared.clone(), camera),
                dir,
                shared,
                wall_ms: T0,
                mono_ms: 0,
                pts_ms: 0,
                first: true,
            }
        }
        fn message(&mut self, key: bool) -> Frame {
            Frame {
                arrival: Arrival {
                    pts: self.pts_ms * 90,
                    wall_ms: self.wall_ms,
                    mono_ms: self.mono_ms,
                },
                key,
                lost_packets: 0,
                data: vec![1; 1000],
                info: std::mem::take(&mut self.first).then(|| Arc::new(info())),
                space: None,
            }
        }
        /// Ten frames per second with a keyframe every `gop` frames.
        fn play(&mut self, frames: usize, gop: usize) {
            for i in 0..frames {
                let f = self.message(i % gop == 0);
                self.writer.frame(f);
                self.pts_ms += 100;
                self.wait(100);
            }
        }
        /// Frames that were waiting somewhere and arrive all at once.
        fn burst(&mut self, frames: usize, gop: usize) {
            for i in 0..frames {
                let f = self.message(i % gop == 0);
                self.writer.frame(f);
                self.pts_ms += 100;
            }
        }
        fn wait(&mut self, ms: i64) {
            self.wall_ms += ms;
            self.mono_ms += ms;
        }
        fn segments(&self) -> Vec<Segment> {
            self.shared.take_changes().saved
        }
        /// Every indexed segment must describe exactly what is in its file.
        fn check(&self, segments: &[Segment]) {
            for s in segments {
                let file = File::open(s.path(self.dir.path())).unwrap();
                let c = mp4::scan(&file).unwrap().unwrap();
                assert_eq!(c.bytes as i64, s.bytes);
                assert_eq!(c.header as i64, s.init_len);
                assert_eq!((c.start, c.duration), (s.media_start, s.media_duration));
                assert_eq!((c.key, &c.codec), (s.key, &s.codec));
                assert_eq!(file.metadata().unwrap().len(), c.bytes);
            }
        }
    }

    fn times(list: &[Segment]) -> Vec<(i64, i64)> {
        list.iter()
            .map(|s| (s.start_ms - T0, s.duration_ms))
            .collect()
    }

    /// Plays ten pictures per second with a keyframe every two seconds. Packets are
    /// lost before the pictures with these numbers.
    fn with_losses(f: &mut Fixture, frames: usize, gop: usize, lost: &[usize]) -> Vec<Segment> {
        for i in 0..frames {
            let mut frame = f.message(i % gop == 0);
            frame.lost_packets = if lost.contains(&i) { 7 } else { 0 };
            f.writer.frame(frame);
            f.pts_ms += 100;
            f.wait(100);
        }
        f.writer.end_run();
        f.segments()
    }

    #[test]
    fn the_end_of_a_finished_file_is_synced_too() {
        let mut f = Fixture::new();
        f.play(50, 10);
        let first = f.shared.to_sync();
        assert_eq!(first.len(), 1);
        // Another five seconds go into this file before the next one begins.
        f.play(100, 10);
        let has_first = |files: &[Arc<File>]| files.iter().any(|x| Arc::ptr_eq(x, &first[0]));
        let files = f.shared.to_sync();
        assert!(has_first(&files));
        assert_eq!(files.len(), 2);
        // Once is enough, nothing is added to it any more.
        let files = f.shared.to_sync();
        assert!(!has_first(&files));
        assert_eq!(files.len(), 1);
    }

    #[test]
    fn damage_lasts_from_the_last_picture_to_the_next_keyframe() {
        let told = |lost: &[usize]| {
            let list = with_losses(&mut Fixture::new(), 200, 20, lost);
            assert_eq!(times(&list), [(0, 10_000), (10_000, 10_000)]);
            let told: Vec<_> = list.iter().map(|s| (s.lost_packets, s.damage)).collect();
            (told[0], told[1])
        };
        let whole = (0, None);
        assert_eq!(told(&[]), (whole, whole));
        assert_eq!(told(&[25]), ((7, Some((2400, 4000))), whole));
        assert_eq!(told(&[25, 27, 65]), ((21, Some((2400, 8000))), whole));
        // Lost just before a keyframe, so only the picture before it stands still.
        assert_eq!(told(&[40]), ((7, Some((3900, 4000))), whole));
        // The same, and the keyframe begins the next file.
        assert_eq!(told(&[100]), ((7, Some((9900, 10_000))), whole));
        assert_eq!(told(&[101]), (whole, (7, Some((0, 2000)))));
        // Nothing was there that could be damaged.
        assert_eq!(told(&[0]), ((7, Some((0, 0))), whole));
        assert_eq!(told(&[0, 25]), ((14, Some((2400, 4000))), whole));
    }

    #[test]
    fn damage_goes_on_in_the_next_file_without_a_keyframe() {
        let list = with_losses(&mut Fixture::new(), 3500, 100_000, &[2990]);
        assert_eq!(times(&list), [(0, 300_000), (300_000, 50_000)]);
        assert_eq!(list[0].damage, Some((298_900, 300_000)));
        assert_eq!(
            (list[1].lost_packets, list[1].damage),
            (0, Some((0, 50_000)))
        );
    }

    #[test]
    fn sound_is_stored_with_its_pictures() {
        let mut f = Fixture::new();
        let with_sound = StreamInfo {
            sound: Some(mp4::Sound {
                entry: b"\0\0\0\x08mp4a".to_vec(),
                codec: "mp4a.40.2".into(),
            }),
            ..info()
        };
        let noise = |i: i64| Noise {
            pts: 5_000_000 + i * 1024,
            length: 1024,
            rate: 16_000,
            picture: None,
            data: vec![9; 50],
            space: None,
        };
        let mut heard = 0;
        for i in 0..250 {
            let mut frame = f.message(i % 10 == 0);
            if i == 0 {
                frame.info = Some(Arc::new(with_sound.clone()));
            }
            f.writer.frame(frame);
            // 16 kHz: a piece takes 64 ms.
            while heard * 64 < f.pts_ms {
                f.writer.sound(noise(heard));
                heard += 1;
            }
            f.pts_ms += 100;
            f.wait(100);
        }
        f.writer.end_run();
        let list = f.segments();
        assert_eq!(list.len(), 3);
        assert!(list.iter().all(|s| s.codec == "avc1.640033,mp4a.40.2"));
        f.check(&list);
        // Cut out again, both are as long as each other.
        let files: Vec<_> = list
            .iter()
            .map(|s| (s.path(f.dir.path()), s.clone()))
            .collect();
        let clip = media::Clip::cut(&files, T0 + 8_000, T0 + 12_000);
        let clip = clip.unwrap().unwrap();
        assert_eq!((clip.start_ms, clip.end_ms), (T0 + 8_000, T0 + 12_000));
        let all: u64 = clip.sources.iter().map(|s| s.len).sum();
        let sound = all - 40 * 1000;
        assert!((61 * 50..=63 * 50).contains(&sound), "{sound}");

        // Where none was announced, it is not even kept.
        let mut f = Fixture::new();
        f.play(5, 10);
        f.writer.sound(noise(0));
        assert!(f.writer.sound.samples.is_empty());
    }

    #[test]
    fn segments_begin_at_keyframes_and_follow_each_other() {
        let mut f = Fixture::new();
        f.play(250, 20);
        f.writer.end_run();
        let list = f.segments();
        assert_eq!(
            times(&list),
            [(0, 10_000), (10_000, 10_000), (20_000, 5000)]
        );
        assert!(list.iter().all(|s| s.key && s.done));
        assert!(list[0].continues_in(&list[1]) && list[1].continues_in(&list[2]));
        f.check(&list);
    }

    #[test]
    fn frames_reach_the_disk_every_second_without_keyframes() {
        let mut f = Fixture::new();
        f.play(300, 10_000);
        let list = f.segments();
        assert_eq!(list.len(), 1);
        assert!(!list[0].done);
        assert!(list[0].duration_ms >= 28_900, "{}", list[0].duration_ms);
        f.check(&list);
    }

    #[test]
    fn a_stream_without_keyframes_is_split_nevertheless() {
        let mut f = Fixture::new();
        f.play(3100, 10_000);
        f.writer.end_run();
        let list = f.segments();
        assert_eq!(times(&list), [(0, 300_000), (300_000, 10_000)]);
        assert_eq!((list[0].key, list[1].key), (true, false));
        assert!(list[0].continues_in(&list[1]));
        f.check(&list);
    }

    #[test]
    fn a_camera_whose_clock_stands_still_is_recorded() {
        let mut f = Fixture::new();
        for i in 0..4000 {
            let frame = f.message(i % 10 == 0);
            f.writer.frame(frame);
            f.wait(100);
            if i == 100 {
                let list = f.segments();
                assert!(list[0].bytes > 50 * 80, "{list:?}");
            }
        }
        f.writer.end_run();
        let list = f.segments();
        assert!(list.len() > 1, "files do not grow without end");
        f.check(&list);
    }

    #[test]
    fn the_first_keyframe_begins_a_file_even_if_it_comes_late() {
        // Some servers begin to send wherever the video is just now.
        for (blind, first) in [(3, 300), (15, 1500)] {
            let mut f = Fixture::new();
            f.play(1, 10_000);
            f.writer.pending.as_mut().unwrap().key = false;
            for _ in 1..blind {
                let frame = f.message(false);
                f.writer.frame(frame);
                f.pts_ms += 100;
                f.wait(100);
            }
            f.play(40, 20);
            f.writer.end_run();
            let list = f.segments();
            assert_eq!(times(&list), [(0, first), (first, 4000)]);
            assert_eq!((list[0].key, list[1].key), (false, true));
            f.check(&list);
        }
    }

    #[test]
    fn reconnecting_starts_a_new_run_at_the_right_time() {
        let mut f = Fixture::new();
        f.play(30, 10);
        f.writer.end_run();
        f.wait(7000);
        f.pts_ms = 123_456;
        f.play(30, 10);
        f.writer.end_run();
        let list = f.segments();
        assert_eq!(times(&list), [(0, 3000), (10_000, 3000)]);
        assert!(!list[0].continues_in(&list[1]));
        f.check(&list);
    }

    /// Header of a stream whose parameters are these. The rest is as in [`info`].
    fn info_with(sps: &[u8]) -> Arc<StreamInfo> {
        let mut entry = b"\0\0\0\x08avc1\0\0\0\0avcC".to_vec();
        let box_at = entry.len() - 8;
        entry.extend([1, sps[1], sps[2], sps[3], 0xff, 0xe1, 0, sps.len() as u8]);
        entry.extend(sps);
        entry.extend([1, 0, 4, 0x68, 0xee, 0x3c, 0x80]);
        let length = (entry.len() - box_at) as u32;
        entry[box_at..box_at + 4].copy_from_slice(&length.to_be_bytes());
        Arc::new(StreamInfo { entry, ..info() })
    }

    #[test]
    fn another_frame_rate_does_not_interrupt_the_recording() {
        // Both from one camera, which goes back and forth between them all day.
        const SLOW: &[u8] = b"\x67\x4d\x00\x33\x8d\x8d\x40\x1e\x00\x21\xf4\xdc\x04\x04\x05\x00\x00\x0e\xa6\x00\x01\x5f\x90\x04";
        const FAST: &[u8] = b"\x67\x4d\x00\x33\x8d\x8d\x40\x1e\x00\x21\xf4\xdc\x04\x04\x05\x00\x00\x03\x00\x00\x03\x00\x01\x5f\x90\x04";
        let mut f = Fixture::new();
        for sps in [SLOW, FAST, SLOW] {
            let mut m = f.message(true);
            m.info = Some(info_with(sps));
            f.first = false;
            f.writer.frame(m);
            f.pts_ms += 100;
            // A large picture arrives later than the small ones after it.
            f.wait(100);
            f.play(30, 31);
            f.wait(400);
            f.pts_ms += 400;
        }
        f.writer.end_run();
        let list = f.segments();
        assert!(
            list.windows(2).all(|w| w[0].continues_in(&w[1])),
            "{:?}",
            times(&list)
        );
        f.check(&list);
    }

    #[test]
    fn a_change_of_the_stream_opens_a_new_file() {
        let mut f = Fixture::new();
        f.play(30, 10);
        let mut other = info();
        other.width = 1920;
        let mut m = f.message(true);
        m.info = Some(Arc::new(other));
        f.writer.frame(m);
        f.writer.end_run();
        let list = f.segments();
        assert_eq!(
            list.iter().map(|s| s.width).collect::<Vec<_>>(),
            [3840, 1920]
        );
        f.check(&list);
    }

    #[test]
    fn a_clock_going_back_never_overwrites_a_recording() {
        let mut f = Fixture::new();
        f.play(100, 10);
        f.wall_ms -= 10_000;
        f.play(100, 10);
        f.writer.end_run();
        f.wall_ms = T0;
        f.play(20, 10);
        f.writer.end_run();
        let list = f.segments();
        f.check(&list);
        let total: i64 = list.iter().map(|s| s.duration_ms).sum();
        assert_eq!(total, 22_000);
    }

    #[test]
    fn the_wall_clock_is_followed_after_it_moved() {
        let mut f = Fixture::new();
        f.play(100, 10);
        f.wall_ms += 3_600_000;
        f.play(200, 10);
        f.writer.end_run();
        let list = f.segments();
        let last = list.last().unwrap();
        assert_eq!(last.end_ms(), f.wall_ms, "{:?}", times(&list));
        f.check(&list);
    }

    /// A camera that froze sends what it has missed as soon as it can.
    #[test]
    fn video_that_waited_gets_the_time_it_was_taken() {
        let mut f = Fixture::new();
        f.play(100, 10);
        f.writer.end_run();
        f.wait(25_000);
        f.burst(250, 10);
        f.play(100, 10);
        f.writer.end_run();
        let list = f.segments();
        let expected = [0, 10_000, 20_000, 30_000, 40_000];
        assert_eq!(list.len(), expected.len(), "{:?}", times(&list));
        for ((start, _), expected) in times(&list).into_iter().zip(expected) {
            assert!((start - expected).abs() <= 300, "{:?}", times(&list));
        }
        f.check(&list);
        let files = std::fs::read_dir(f.dir.path().join("cam")).unwrap();
        let files = files.flat_map(|day| std::fs::read_dir(day.unwrap().path()).unwrap());
        let files = files.flat_map(|hour| std::fs::read_dir(hour.unwrap().path()).unwrap());
        assert_eq!(files.count(), list.len(), "no file is left behind");
    }

    #[test]
    fn a_short_run_that_waited_gets_the_right_time_too() {
        let mut f = Fixture::new();
        f.wait(5000);
        f.burst(50, 10);
        f.writer.end_run();
        let list = f.segments();
        assert_eq!(times(&list), [(100, 5000)]);
        f.check(&list);
    }

    /// Lost packets sent again hold up everything behind them.
    #[test]
    fn a_congested_network_does_not_move_recorded_time() {
        let mut f = Fixture::new();
        f.play(100, 10);
        f.wait(3000);
        f.play(200, 10);
        f.burst(30, 10);
        f.play(100, 10);
        f.writer.end_run();
        let list = f.segments();
        assert!(
            list.windows(2)
                .all(|w| w[0].end_ms() == w[1].start_ms && w[0].continues_in(&w[1])),
            "{:?}",
            times(&list)
        );
        assert_eq!(times(&list)[0].0, 0);
        assert_eq!(list.last().unwrap().end_ms(), f.wall_ms);
        f.check(&list);
    }

    #[test]
    fn a_camera_clock_ahead_does_not_push_video_into_older_video() {
        let mut f = Fixture::new();
        f.play(100, 10);
        f.writer.end_run();
        f.play(20, 10);
        f.pts_ms += 5000;
        f.play(200, 10);
        f.writer.end_run();
        let list = f.segments();
        assert_eq!(times(&list)[1].0, 10_000, "{:?}", times(&list));
        f.check(&list);
    }

    #[test]
    fn writing_continues_after_the_disk_failed() {
        let mut f = Fixture::new();
        f.play(100, 10);
        // Make the directory of the next file impossible to create.
        let camera = f.dir.path().join("cam");
        let aside = f.dir.path().join("aside");
        std::fs::rename(&camera, &aside).unwrap();
        std::fs::write(&camera, "").unwrap();
        let repair = std::thread::spawn({
            let camera = camera.clone();
            move || {
                std::thread::sleep(Duration::from_millis(1500));
                std::fs::remove_file(&camera).unwrap();
                std::fs::rename(&aside, &camera).unwrap();
            }
        });
        f.play(100, 10);
        repair.join().unwrap();
        f.writer.end_run();
        let list = f.segments();
        let total: i64 = list.iter().map(|s| s.duration_ms).sum();
        assert_eq!(total, 20_000, "nothing is lost");
        f.check(&list);
        assert!(lock(&f.shared.cameras)[0].get().write_errors > 0);
        assert_eq!(lock(&f.shared.cameras)[0].get().error, None);
    }

    #[test]
    fn a_broken_disk_does_not_hold_up_the_end() {
        let mut f = Fixture::new();
        // No directory for the camera can be made there.
        std::fs::write(f.dir.path().join("cam"), "").unwrap();
        f.shared.stop();
        let started = Instant::now();
        f.play(80, 10);
        f.writer.end_run();
        assert!(f.segments().is_empty());
        let took = started.elapsed();
        assert!(took < Duration::from_secs(9), "{took:?}");
    }
}
