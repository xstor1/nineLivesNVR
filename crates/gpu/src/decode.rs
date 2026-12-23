//! Decodes video on the card and leaves the pictures there.

use std::ffi::{c_int, c_uint, c_ulong, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::null_mut;
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::{Context as _, Result, anyhow, bail, ensure};

use crate::cuda::{Buffer, Cuda};
use crate::sys::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    H264,
    H265,
}

impl Codec {
    fn number(self) -> c_int {
        match self {
            Self::H264 => CODEC_H264,
            Self::H265 => CODEC_HEVC,
        }
    }
}

/// How brightness and colour differences turn into red, green and blue.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colour {
    /// Share of red and blue in the brightness.
    pub red: f32,
    pub blue: f32,
    pub full_range: bool,
}

impl Colour {
    pub const BT601: Self = Self {
        red: 0.299,
        blue: 0.114,
        full_range: false,
    };
    pub const BT709: Self = Self {
        red: 0.2126,
        blue: 0.0722,
        full_range: false,
    };

    fn of(format: &VideoFormat) -> Self {
        let base = match format.matrix {
            1 => Self::BT709,
            4..=6 => Self::BT601,
            // Not stated. Players guess by the size of the picture.
            _ if format.coded_height >= 720 => Self::BT709,
            _ => Self::BT601,
        };
        Self {
            full_range: format.signal_bits & 8 != 0,
            ..base
        }
    }
}

/// Memory of pictures that are no longer needed, for the next ones.
#[derive(Clone)]
pub struct Pool(Arc<PoolInner>);

struct PoolInner {
    cuda: Arc<Cuda>,
    limit: usize,
    state: Mutex<PoolState>,
}

#[derive(Default)]
struct PoolState {
    free: Vec<Buffer>,
    used: usize,
}

impl Pool {
    /// At most `limit` pictures exist at the same time.
    pub fn new(cuda: &Arc<Cuda>, limit: usize) -> Self {
        Self(Arc::new(PoolInner {
            cuda: cuda.clone(),
            limit,
            state: Mutex::default(),
        }))
    }

    /// `None` if all pictures are still in use.
    fn take(&self, bytes: usize) -> Result<Option<Buffer>> {
        let mut state = self.0.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.used >= self.0.limit {
            return Ok(None);
        }
        // The size changes only when the camera changes its resolution.
        state.free.retain(|b| b.len() == bytes);
        let buffer = match state.free.pop() {
            Some(buffer) => buffer,
            None => self.0.cuda.alloc(bytes)?,
        };
        state.used += 1;
        Ok(Some(buffer))
    }
}

/// A picture on the card: brightness first, then colour at half the resolution
/// (NV12), without gaps between rows.
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub colour: Colour,
    buffer: Option<Buffer>,
    pool: Pool,
}

impl Image {
    pub fn bytes(width: usize, height: usize) -> usize {
        width * height * 3 / 2
    }

    /// Makes a picture from data in the same layout.
    pub fn upload(
        pool: &Pool,
        width: usize,
        height: usize,
        colour: Colour,
        data: &[u8],
    ) -> Result<Self> {
        ensure!(
            width.is_multiple_of(2)
                && height.is_multiple_of(2)
                && data.len() == Self::bytes(width, height),
            "the picture has a wrong size"
        );
        let buffer = pool.take(data.len())?.context("no picture is free")?;
        let image = Self {
            width,
            height,
            colour,
            buffer: Some(buffer),
            pool: pool.clone(),
        };
        image.buffer()?.upload(data)?;
        Ok(image)
    }

    pub(crate) fn buffer(&self) -> Result<&Buffer> {
        self.buffer.as_ref().context("the picture is gone")
    }

    pub fn download(&self) -> Result<Vec<u8>> {
        let mut data = vec![0; Self::bytes(self.width, self.height)];
        self.buffer()?.download(&mut data)?;
        Ok(data)
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        let mut state = self
            .pool
            .0
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.used -= 1;
        state.free.extend(self.buffer.take());
    }
}

pub struct Picture {
    /// As passed to [`Decoder::push`] with the frame.
    pub timestamp: i64,
    pub image: Image,
}

/// What came out of the frames pushed so far. Counters only grow.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counters {
    pub decoded: u64,
    /// The data was damaged or referred to a lost frame.
    pub damaged: u64,
    /// Wanted, but all pictures of the pool were in use.
    pub dropped: u64,
}

type Wanted = Box<dyn FnMut(i64) -> bool + Send>;

/// Frames come in the order of decoding. If the time of one is before that of
/// the last one by less than this, it has to be shown before it. Anything more
/// is a clock that was set.
const MOST_REORDER: i64 = 5 * CLOCK_RATE;
const CLOCK_RATE: i64 = 90_000;

/// Who decides when a picture is shown.
///
/// Many cameras do not say that they never reorder frames. For these the parser
/// would hold back as many pictures as the level of the stream allows, up to 16,
/// and hand them out together at the next keyframe. So pictures are taken as
/// soon as they are decoded, until the times of frames show that the camera does
/// reorder them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    AsDecoded,
    /// The parser puts pictures in order. Those up to this time are either out
    /// already or come too late.
    ByParser {
        after: Option<i64>,
    },
}

/// Everything the callbacks of the parser need.
struct State {
    cuda: Arc<Cuda>,
    api: VideoApi,
    codec: Codec,
    decoder: Handle,
    order: Order,
    /// Of the frame that is being decoded.
    timestamp: Option<i64>,
    format: Option<VideoFormat>,
    width: usize,
    height: usize,
    pool: Pool,
    wanted: Wanted,
    pictures: Vec<Picture>,
    counters: Counters,
    problem: Option<anyhow::Error>,
}

/// Decoder of one camera.
pub struct Decoder {
    parser: Handle,
    /// Made by `Box::into_raw`. The parser keeps the same pointer for its
    /// callbacks, so there must be no reference while it runs.
    state: *mut State,
}

// SAFETY: the handles are not bound to a thread, every call makes the context
// current first. There is no access from two threads, as it needs `&mut self`.
unsafe impl Send for Decoder {}

impl Decoder {
    /// `wanted` decides by the timestamp which pictures are copied out of the
    /// decoder. The others cost only the decoding.
    pub fn new(
        cuda: &Arc<Cuda>,
        codec: Codec,
        pool: Pool,
        wanted: impl FnMut(i64) -> bool + Send + 'static,
    ) -> Result<Self> {
        let state = Box::new(State {
            cuda: cuda.clone(),
            api: VideoApi::load()?,
            codec,
            decoder: null_mut(),
            order: Order::AsDecoded,
            timestamp: None,
            format: None,
            width: 0,
            height: 0,
            pool,
            wanted: Box::new(wanted),
            pictures: Vec::new(),
            counters: Counters::default(),
            problem: None,
        });
        let create_parser = state.api.create_parser;
        // From here on dropping it cleans up, so nothing may fail before.
        let mut decoder = Self {
            parser: null_mut(),
            state: Box::into_raw(state),
        };
        let mut params = ParserParams {
            codec: codec.number(),
            max_surfaces: 1,
            clock_rate: CLOCK_RATE as c_uint,
            error_threshold: 100,
            // Ignored if the stream does not promise its order, see `Order`.
            max_display_delay: 0,
            bits: 0,
            reserved1: [0; 4],
            user: decoder.state.cast(),
            sequence: Some(on_sequence),
            decode: Some(on_decode),
            display: Some(on_display),
            operating_point: null_mut(),
            sei: null_mut(),
            reserved2: [null_mut(); 5],
            extended_format: null_mut(),
        };
        let _entered = cuda.enter()?;
        // SAFETY: both pointers are valid during the call. The user pointer
        // stays valid until `drop`, which destroys the parser first.
        let code = unsafe { create_parser(&mut decoder.parser, &mut params) };
        cuda.check("make a parser on", code)?;
        Ok(decoder)
    }

    /// Decodes one complete frame with start codes (Annex B) and returns the
    /// wanted pictures that are ready. Times have to grow, at 90 kHz, unless the
    /// camera reorders frames.
    pub fn push(&mut self, data: &[u8], timestamp: i64) -> Result<Vec<Picture>> {
        self.state_mut().next(timestamp);
        self.parse(data, timestamp, PACKET_TIMESTAMP | PACKET_END_OF_PICTURE)
    }

    /// Nothing more comes. Returns the wanted pictures that still waited for their
    /// turn, if the camera reorders frames.
    pub fn finish(&mut self) -> Result<Vec<Picture>> {
        self.parse(&[], 0, PACKET_END_OF_STREAM)
    }

    /// Frames were lost. The next one does not follow the last one.
    pub fn interrupted(&mut self) -> Result<()> {
        let result = self.parse(&[], 0, PACKET_DISCONTINUITY).map(drop);
        let state = self.state_mut();
        (state.order, state.timestamp) = (Order::AsDecoded, None);
        result
    }

    pub fn counters(&self) -> Counters {
        self.state().counters
    }

    fn state(&self) -> &State {
        // SAFETY: the pointer comes from a box and is valid until `drop`.
        // Callbacks change the state only during `parse`, which has `&mut self`.
        unsafe { &*self.state }
    }

    fn state_mut(&mut self) -> &mut State {
        // SAFETY: as in `state`; `&mut self` excludes any other reference.
        unsafe { &mut *self.state }
    }

    fn parse(&mut self, data: &[u8], timestamp: i64, flags: c_ulong) -> Result<Vec<Picture>> {
        let cuda = self.state().cuda.clone();
        let _entered = cuda.enter()?;
        let mut packet = Packet {
            flags,
            size: data.len() as c_ulong,
            payload: data.as_ptr(),
            timestamp,
        };
        let parse = self.state().api.parse;
        // SAFETY: the parser exists and the packet with its data outlives the
        // call. The parser calls back only in this thread during the call; the
        // callbacks get at the state through the pointer given to `new`, and
        // no reference to it is alive here meanwhile.
        let code = unsafe { parse(self.parser, &mut packet) };
        // SAFETY: the parser has returned, so this is the only reference.
        let state = unsafe { &mut *self.state };
        let pictures = std::mem::take(&mut state.pictures);
        if let Some(problem) = state.problem.take() {
            return Err(problem);
        }
        cuda.check("decode on", code)?;
        Ok(pictures)
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: made by `Box::into_raw` in `new` and taken back only here.
        // It is used again as a pointer only by the parser, which refers to it
        // in callbacks alone, and destroying a parser causes none.
        let state = unsafe { Box::from_raw(self.state) };
        let Ok(_entered) = state.cuda.enter() else {
            return;
        };
        // SAFETY: the handles were made by the matching functions and are not
        // used again. The parser goes first, it may still refer to the decoder.
        unsafe {
            if !self.parser.is_null() {
                (state.api.destroy_parser)(self.parser);
            }
            if !state.decoder.is_null() {
                (state.api.destroy_decoder)(state.decoder);
            }
        }
    }
}

impl State {
    fn next(&mut self, timestamp: i64) {
        let last = self.timestamp.replace(timestamp);
        let back = last.map_or(0, |last| last - timestamp);
        if self.order == Order::AsDecoded && (1..MOST_REORDER).contains(&back) {
            self.order = Order::ByParser { after: last };
        }
    }

    /// The parser says that it is the turn of a picture.
    fn turn(&mut self, info: &DisplayInfo) -> Result<()> {
        // The two halves of an interlaced picture are decoded one by one.
        let interlaced = self.format.is_some_and(|f| f.progressive == 0);
        match self.order {
            Order::AsDecoded if !interlaced => return Ok(()),
            Order::ByParser { after: Some(after) } if info.timestamp <= after => return Ok(()),
            Order::ByParser { .. } => self.order = Order::ByParser { after: None },
            Order::AsDecoded => {}
        }
        self.display(info)
    }

    fn decoded(&mut self, index: c_int) -> Result<()> {
        let progressive = self.format.is_some_and(|f| f.progressive != 0);
        match self.timestamp {
            Some(timestamp) if progressive && self.order == Order::AsDecoded => {
                self.display(&DisplayInfo {
                    index,
                    progressive: 1,
                    top_field_first: 1,
                    repeat_first_field: 0,
                    timestamp,
                })
            }
            _ => Ok(()),
        }
    }

    /// Runs a callback. Panics must not cross into foreign code.
    fn guard(&mut self, work: impl FnOnce(&mut Self) -> Result<c_int>) -> c_int {
        let result = catch_unwind(AssertUnwindSafe(|| work(self)));
        match result.unwrap_or_else(|_| Err(anyhow!("the decoder failed"))) {
            Ok(code) => code,
            Err(problem) => {
                self.problem.get_or_insert(problem);
                0
            }
        }
    }

    /// The camera sent the description of its stream. Returns the number of
    /// surfaces the parser may use.
    fn sequence(&mut self, format: &VideoFormat) -> Result<c_int> {
        let surfaces = c_int::from(format.min_surfaces.max(1)) + 1;
        let same = self.format.as_ref().is_some_and(|old| {
            let key = |f: &VideoFormat| {
                let d = f.display;
                (
                    (f.coded_width, f.coded_height, f.min_surfaces),
                    (d.left, d.top, d.right, d.bottom),
                    (f.matrix, f.signal_bits, f.progressive),
                )
            };
            key(old) == key(format)
        });
        if same && !self.decoder.is_null() {
            return Ok(surfaces);
        }
        ensure!(
            format.chroma == CHROMA_420 && format.luma_minus8 == 0,
            "the camera sends a colour format the graphics card cannot decode here; \
             set it to 8 bits, 4:2:0"
        );
        let mut caps = DecodeCaps {
            codec: self.codec.number(),
            chroma: format.chroma,
            ..DecodeCaps::default()
        };
        // SAFETY: a context is current during callbacks, `caps` is valid.
        let code = unsafe { (self.api.caps)(&mut caps) };
        self.cuda.check("ask", code)?;
        if caps.supported == 0
            || format.coded_width > caps.max_width
            || format.coded_height > caps.max_height
        {
            bail!(
                "the graphics card cannot decode {:?} at {}x{}",
                self.codec,
                format.coded_width,
                format.coded_height
            );
        }
        if !self.decoder.is_null() {
            // SAFETY: the parser asks for a new format only between pictures.
            unsafe { (self.api.destroy_decoder)(self.decoder) };
            self.decoder = null_mut();
            self.format = None;
        }
        let d = format.display;
        let (width, height) = ((d.right - d.left).max(0), (d.bottom - d.top).max(0));
        ensure!(width >= 32 && height >= 32, "the picture is too small");
        // Colour has half the resolution, so sizes have to be even.
        self.width = (width as usize) & !1;
        self.height = (height as usize) & !1;
        let short = |v: c_int| i16::try_from(v).unwrap_or(i16::MAX);
        let mut info = CreateInfo {
            width: format.coded_width.into(),
            height: format.coded_height.into(),
            decode_surfaces: surfaces as c_ulong,
            codec: self.codec.number(),
            chroma: format.chroma,
            flags: PREFER_CUVID,
            bit_depth_minus8: 0,
            intra_only: 0,
            max_width: format.coded_width.into(),
            max_height: format.coded_height.into(),
            reserved1: 0,
            display_area: ShortRect {
                left: short(d.left),
                top: short(d.top),
                right: short(d.right),
                bottom: short(d.bottom),
            },
            output_format: SURFACE_NV12,
            deinterlace: if format.progressive == 0 {
                DEINTERLACE_BOB
            } else {
                DEINTERLACE_WEAVE
            },
            target_width: self.width as c_ulong,
            target_height: self.height as c_ulong,
            output_surfaces: 1,
            lock: null_mut(),
            target_rect: ShortRect::default(),
            enable_histogram: 0,
            reserved2: [0; 4],
        };
        // SAFETY: a context is current and both pointers are valid.
        let code = unsafe { (self.api.create_decoder)(&mut self.decoder, &mut info) };
        self.cuda.check("make a decoder on", code)?;
        self.format = Some(*format);
        Ok(surfaces)
    }

    fn display(&mut self, info: &DisplayInfo) -> Result<()> {
        self.counters.decoded += 1;
        if !(self.wanted)(info.timestamp) {
            return Ok(());
        }
        let format = self.format.context("a picture without a format")?;
        let mut params = ProcParams {
            progressive: info.progressive,
            second_field: 0,
            top_field_first: info.top_field_first,
            unpaired_field: c_int::from(info.repeat_first_field < 0),
            reserved_flags: 0,
            reserved_zero: 0,
            raw_input: 0,
            raw_input_pitch: 0,
            raw_input_format: 0,
            raw_output: 0,
            raw_output_pitch: 0,
            reserved1: 0,
            stream: null_mut(),
            reserved: [0; 46],
            histogram: null_mut(),
            reserved2: [null_mut()],
        };
        let mut status = DecodeStatus {
            status: 0,
            reserved: [0; 31],
            reserved2: [null_mut(); 8],
        };
        let (mut address, mut pitch): (DevicePtr, c_uint) = (0, 0);
        // SAFETY: the decoder exists, because `format` is set only together
        // with it. All pointers are valid for the calls.
        let (code, status_code) = unsafe {
            let code = (self.api.map)(
                self.decoder,
                info.index,
                &mut address,
                &mut pitch,
                &mut params,
            );
            let status_code = (self.api.status)(self.decoder, info.index, &mut status);
            (code, status_code)
        };
        self.cuda.check("get a picture from", code)?;
        let copied = if status_code == 0 && status.status >= STATUS_ERROR {
            self.counters.damaged += 1;
            Ok(None)
        } else {
            let copied = self.copy(address, pitch as usize, &format);
            // Copying may go on after the call; the picture has to stay for it.
            self.cuda.finish().and(copied)
        };
        // SAFETY: the picture was mapped above and is unmapped exactly once.
        let code = unsafe { (self.api.unmap)(self.decoder, address) };
        self.cuda.check("return a picture to", code)?;
        self.pictures.extend(copied?.map(|image| Picture {
            timestamp: info.timestamp,
            image,
        }));
        Ok(())
    }

    fn copy(
        &mut self,
        address: DevicePtr,
        pitch: usize,
        format: &VideoFormat,
    ) -> Result<Option<Image>> {
        let (width, height) = (self.width, self.height);
        let Some(buffer) = self.pool.take(Image::bytes(width, height))? else {
            self.counters.dropped += 1;
            return Ok(None);
        };
        let image = Image {
            width,
            height,
            colour: Colour::of(format),
            buffer: Some(buffer),
            pool: self.pool.clone(),
        };
        // SAFETY: the driver returned a mapped NV12 surface of the target size:
        // `height` rows of brightness followed by half as many of colour. It
        // stays mapped until this function has returned.
        unsafe {
            let to = image.buffer()?;
            self.cuda.copy_rows(address, pitch, to, 0, width, height)?;
            self.cuda.copy_rows(
                address + (pitch * height) as DevicePtr,
                pitch,
                to,
                width * height,
                width,
                height / 2,
            )?;
        }
        Ok(Some(image))
    }
}

/// # Safety
/// `user` must be the state given to the parser, `format` valid for reading.
unsafe extern "C" fn on_sequence(user: *mut c_void, format: *mut VideoFormat) -> c_int {
    // SAFETY: the parser passes back the pointer from `Decoder::new`, where the
    // state is alive and not borrowed, see `Decoder::parse`. The format is
    // valid during the callback.
    let (state, format) = unsafe { (&mut *user.cast::<State>(), &*format) };
    state.guard(|s| s.sequence(format))
}

/// # Safety
/// As for `on_sequence`.
unsafe extern "C" fn on_decode(user: *mut c_void, picture: *mut PictureParams) -> c_int {
    // SAFETY: as in `on_sequence`.
    let state = unsafe { &mut *user.cast::<State>() };
    state.guard(|s| {
        ensure!(!s.decoder.is_null(), "a picture without a format");
        // SAFETY: the decoder exists and the parser filled the parameters in.
        let (code, index) = unsafe { ((s.api.decode)(s.decoder, picture), (*picture).index) };
        s.cuda.check("decode on", code)?;
        s.decoded(index)?;
        Ok(1)
    })
}

/// # Safety
/// As for `on_sequence`; `info` is null at the end of the stream.
unsafe extern "C" fn on_display(user: *mut c_void, info: *mut DisplayInfo) -> c_int {
    if info.is_null() {
        return 1;
    }
    // SAFETY: as in `on_sequence`.
    let (state, info) = unsafe { (&mut *user.cast::<State>(), &*info) };
    state.guard(|s| s.turn(info).map(|()| 1))
}
