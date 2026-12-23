//! Declarations of the driver's libraries, only what is used.
//!
//! Written after the headers of FFmpeg's nv-codec-headers n12.0.16.2 (MIT, ©
//! NVIDIA Corporation, see THIRD_PARTY.md). Sizes are checked against the C
//! compiler's below.

#![allow(non_snake_case, reason = "names of the C headers")]

use std::ffi::{c_char, c_int, c_short, c_uchar, c_uint, c_ulong, c_ulonglong, c_void};

pub type Device = c_int;
pub type Context = *mut c_void;
pub type DevicePtr = c_ulonglong;
pub type Handle = *mut c_void;

/// Loads the functions of one library into a structure.
macro_rules! library {
    ($name:ident, $files:expr, { $($field:ident = $symbol:literal: fn($($arg:ty),*);)* }) => {
        pub struct $name {
            $(pub $field: unsafe extern "C" fn($($arg),*) -> c_int,)*
            // Keeps the code the pointers above refer to in memory.
            _library: libloading::Library,
        }
        impl $name {
            pub fn load() -> anyhow::Result<Self> {
                let mut problem = None;
                for file in $files {
                    // SAFETY: these are the vendor's libraries. Their
                    // initialisers have no preconditions.
                    let library = match unsafe { libloading::Library::new(file) } {
                        Ok(library) => library,
                        Err(e) => { problem = Some(e); continue; }
                    };
                    return Ok(Self {
                        $($field: {
                            type Function = unsafe extern "C" fn($($arg),*) -> c_int;
                            // SAFETY: the type repeats the declaration in the
                            // vendor's header for exactly this symbol.
                            let symbol = unsafe { library.get::<Function>($symbol)? };
                            *symbol
                        },)*
                        _library: library,
                    });
                }
                Err(anyhow::anyhow!(
                    "cannot load the NVIDIA driver library: {}",
                    problem.map(|e| e.to_string()).unwrap_or_default()
                ))
            }
        }
    };
}

library!(CudaApi, ["libcuda.so.1", "libcuda.so"], {
    init = b"cuInit": fn(c_uint);
    device_get = b"cuDeviceGet": fn(*mut Device, c_int);
    device_name = b"cuDeviceGetName": fn(*mut c_char, c_int, Device);
    primary_set_flags = b"cuDevicePrimaryCtxSetFlags_v2": fn(Device, c_uint);
    primary_retain = b"cuDevicePrimaryCtxRetain": fn(*mut Context, Device);
    primary_release = b"cuDevicePrimaryCtxRelease_v2": fn(Device);
    push = b"cuCtxPushCurrent_v2": fn(Context);
    pop = b"cuCtxPopCurrent_v2": fn(*mut Context);
    alloc = b"cuMemAlloc_v2": fn(*mut DevicePtr, usize);
    free = b"cuMemFree_v2": fn(DevicePtr);
    copy_2d = b"cuMemcpy2D_v2": fn(*const Copy2d);
    download = b"cuMemcpyDtoH_v2": fn(*mut c_void, DevicePtr, usize);
    upload = b"cuMemcpyHtoD_v2": fn(DevicePtr, *const c_void, usize);
    set = b"cuMemsetD8_v2": fn(DevicePtr, c_uchar, usize);
    synchronize = b"cuCtxSynchronize": fn();
    module_load = b"cuModuleLoadData": fn(*mut Handle, *const c_void);
    module_unload = b"cuModuleUnload": fn(Handle);
    module_function = b"cuModuleGetFunction": fn(*mut Handle, Handle, *const c_char);
    launch = b"cuLaunchKernel": fn(
        Handle, c_uint, c_uint, c_uint, c_uint, c_uint, c_uint, c_uint,
        Handle, *mut *mut c_void, *mut *mut c_void);
    error_string = b"cuGetErrorString": fn(c_int, *mut *const c_char);
});

library!(VideoApi, ["libnvcuvid.so.1", "libnvcuvid.so"], {
    caps = b"cuvidGetDecoderCaps": fn(*mut DecodeCaps);
    create_parser = b"cuvidCreateVideoParser": fn(*mut Handle, *mut ParserParams);
    parse = b"cuvidParseVideoData": fn(Handle, *mut Packet);
    destroy_parser = b"cuvidDestroyVideoParser": fn(Handle);
    create_decoder = b"cuvidCreateDecoder": fn(*mut Handle, *mut CreateInfo);
    destroy_decoder = b"cuvidDestroyDecoder": fn(Handle);
    decode = b"cuvidDecodePicture": fn(Handle, *mut PictureParams);
    status = b"cuvidGetDecodeStatus": fn(Handle, c_int, *mut DecodeStatus);
    map = b"cuvidMapVideoFrame64": fn(Handle, c_int, *mut DevicePtr, *mut c_uint, *mut ProcParams);
    unmap = b"cuvidUnmapVideoFrame64": fn(Handle, DevicePtr);
});

/// `CU_CTX_SCHED_BLOCKING_SYNC`: threads sleep while the card works.
pub const SCHED_BLOCKING_SYNC: c_uint = 4;
/// `CU_MEMORYTYPE_DEVICE`
pub const MEMORY_DEVICE: c_uint = 2;

pub const CODEC_H264: c_int = 4;
pub const CODEC_HEVC: c_int = 8;
pub const CHROMA_420: c_int = 1;
pub const SURFACE_NV12: c_int = 0;
pub const PREFER_CUVID: c_ulong = 4;
pub const DEINTERLACE_WEAVE: c_int = 0;
pub const DEINTERLACE_BOB: c_int = 1;
pub const PACKET_END_OF_STREAM: c_ulong = 1;
pub const PACKET_TIMESTAMP: c_ulong = 2;
pub const PACKET_DISCONTINUITY: c_ulong = 4;
pub const PACKET_END_OF_PICTURE: c_ulong = 8;
/// `cuvidDecodeStatus_Error` and everything above it.
pub const STATUS_ERROR: c_int = 8;

#[repr(C)]
pub struct Copy2d {
    pub src_x: usize,
    pub src_y: usize,
    pub src_type: c_uint,
    pub src_host: *const c_void,
    pub src_device: DevicePtr,
    pub src_array: Handle,
    pub src_pitch: usize,
    pub dst_x: usize,
    pub dst_y: usize,
    pub dst_type: c_uint,
    pub dst_host: *mut c_void,
    pub dst_device: DevicePtr,
    pub dst_array: Handle,
    pub dst_pitch: usize,
    pub width: usize,
    pub height: usize,
}

#[repr(C)]
#[derive(Default)]
pub struct DecodeCaps {
    pub codec: c_int,
    pub chroma: c_int,
    pub bit_depth_minus8: c_uint,
    pub reserved1: [c_uint; 3],
    pub supported: c_uchar,
    pub decoders: c_uchar,
    pub output_formats: u16,
    pub max_width: c_uint,
    pub max_height: c_uint,
    pub max_macroblocks: c_uint,
    pub min_width: u16,
    pub min_height: u16,
    pub histogram: c_uchar,
    pub counter_bit_depth: c_uchar,
    pub max_histogram_bins: u16,
    pub reserved3: [c_uint; 10],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ShortRect {
    pub left: c_short,
    pub top: c_short,
    pub right: c_short,
    pub bottom: c_short,
}

#[repr(C)]
pub struct CreateInfo {
    pub width: c_ulong,
    pub height: c_ulong,
    pub decode_surfaces: c_ulong,
    pub codec: c_int,
    pub chroma: c_int,
    pub flags: c_ulong,
    pub bit_depth_minus8: c_ulong,
    pub intra_only: c_ulong,
    pub max_width: c_ulong,
    pub max_height: c_ulong,
    pub reserved1: c_ulong,
    pub display_area: ShortRect,
    pub output_format: c_int,
    pub deinterlace: c_int,
    pub target_width: c_ulong,
    pub target_height: c_ulong,
    pub output_surfaces: c_ulong,
    pub lock: Handle,
    pub target_rect: ShortRect,
    pub enable_histogram: c_ulong,
    pub reserved2: [c_ulong; 4],
}

#[repr(C)]
pub struct ProcParams {
    pub progressive: c_int,
    pub second_field: c_int,
    pub top_field_first: c_int,
    pub unpaired_field: c_int,
    pub reserved_flags: c_uint,
    pub reserved_zero: c_uint,
    pub raw_input: c_ulonglong,
    pub raw_input_pitch: c_uint,
    pub raw_input_format: c_uint,
    pub raw_output: c_ulonglong,
    pub raw_output_pitch: c_uint,
    pub reserved1: c_uint,
    pub stream: Handle,
    pub reserved: [c_uint; 46],
    pub histogram: *mut c_ulonglong,
    pub reserved2: [*mut c_void; 1],
}

#[repr(C)]
pub struct DecodeStatus {
    pub status: c_int,
    pub reserved: [c_uint; 31],
    pub reserved2: [*mut c_void; 8],
}

/// Made by the parser and handed on to the decoder; only the start is read.
#[repr(C)]
pub struct PictureParams {
    pub width_macroblocks: c_int,
    pub height_macroblocks: c_int,
    pub index: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct IntRect {
    pub left: c_int,
    pub top: c_int,
    pub right: c_int,
    pub bottom: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoFormat {
    pub codec: c_int,
    pub frame_rate: [c_uint; 2],
    pub progressive: c_uchar,
    pub luma_minus8: c_uchar,
    pub chroma_minus8: c_uchar,
    pub min_surfaces: c_uchar,
    pub coded_width: c_uint,
    pub coded_height: c_uint,
    pub display: IntRect,
    pub chroma: c_int,
    pub bitrate: c_uint,
    pub aspect: [c_int; 2],
    /// `video_format` in bits 0 to 2, `video_full_range_flag` in bit 3.
    pub signal_bits: c_uchar,
    pub primaries: c_uchar,
    pub transfer: c_uchar,
    pub matrix: c_uchar,
    pub header_length: c_uint,
}

#[repr(C)]
pub struct Packet {
    pub flags: c_ulong,
    pub size: c_ulong,
    pub payload: *const c_uchar,
    pub timestamp: i64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DisplayInfo {
    pub index: c_int,
    pub progressive: c_int,
    pub top_field_first: c_int,
    pub repeat_first_field: c_int,
    pub timestamp: i64,
}

pub type SequenceCallback = unsafe extern "C" fn(*mut c_void, *mut VideoFormat) -> c_int;
pub type DecodeCallback = unsafe extern "C" fn(*mut c_void, *mut PictureParams) -> c_int;
pub type DisplayCallback = unsafe extern "C" fn(*mut c_void, *mut DisplayInfo) -> c_int;

#[repr(C)]
pub struct ParserParams {
    pub codec: c_int,
    pub max_surfaces: c_uint,
    pub clock_rate: c_uint,
    pub error_threshold: c_uint,
    pub max_display_delay: c_uint,
    pub bits: c_uint,
    pub reserved1: [c_uint; 4],
    pub user: *mut c_void,
    pub sequence: Option<SequenceCallback>,
    pub decode: Option<DecodeCallback>,
    pub display: Option<DisplayCallback>,
    pub operating_point: *mut c_void,
    pub sei: *mut c_void,
    pub reserved2: [*mut c_void; 5],
    pub extended_format: *mut c_void,
}

// Sizes printed by a C program that includes the original headers.
const _: () = {
    assert!(size_of::<Copy2d>() == 128);
    assert!(size_of::<DecodeCaps>() == 88);
    assert!(size_of::<CreateInfo>() == 176);
    assert!(size_of::<ProcParams>() == 264);
    assert!(size_of::<DecodeStatus>() == 192);
    assert!(size_of::<VideoFormat>() == 64);
    assert!(size_of::<Packet>() == 32);
    assert!(size_of::<DisplayInfo>() == 24);
    assert!(size_of::<ParserParams>() == 136);
};
