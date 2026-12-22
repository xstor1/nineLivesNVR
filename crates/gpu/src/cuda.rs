//! The graphics card and its memory.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::marker::PhantomData;
use std::ptr::null_mut;
use std::sync::Arc;

use anyhow::{Result, bail, ensure};

use crate::sys::{Context, Copy2d, CudaApi, Device, DevicePtr, MEMORY_DEVICE, SCHED_BLOCKING_SYNC};

/// One graphics card, shared by everything in this process.
///
/// It uses the primary context of the card, as ONNX Runtime does, so memory can
/// be handed over without copying.
pub struct Cuda {
    pub(crate) api: CudaApi,
    device: Device,
    context: Context,
}

// SAFETY: the context is an opaque handle that the driver allows to be used
// from any thread; every call makes it current first, see `Cuda::enter`.
unsafe impl Send for Cuda {}
// SAFETY: as above. The functions called with a shared reference are
// documented as thread-safe.
unsafe impl Sync for Cuda {}

/// While this exists, calls of this thread go to the card.
pub(crate) struct Entered<'a> {
    cuda: &'a Cuda,
    // The context is current only in the thread that made it so.
    _not_send: PhantomData<*const ()>,
}

impl Drop for Entered<'_> {
    fn drop(&mut self) {
        let mut context = null_mut();
        // SAFETY: `enter` pushed a context in this thread and guards are
        // dropped in the reverse order. `context` is valid for writing.
        unsafe { (self.cuda.api.pop)(&mut context) };
    }
}

impl Cuda {
    pub fn open(number: i32) -> Result<Arc<Self>> {
        let api = CudaApi::load()?;
        let (mut device, mut context) = (0, null_mut());
        // SAFETY: `init` comes first as required, the pointers are valid for
        // writing, and the device exists if `device_get` succeeded. Flags may
        // be set only before the context is used, so errors there are ignored.
        unsafe {
            check(&api, "start", (api.init)(0))?;
            check(&api, "find", (api.device_get)(&mut device, number))?;
            (api.primary_set_flags)(device, SCHED_BLOCKING_SYNC);
            check(&api, "open", (api.primary_retain)(&mut context, device))?;
        }
        Ok(Arc::new(Self {
            api,
            device,
            context,
        }))
    }

    pub fn name(&self) -> String {
        let mut name: [c_char; 128] = [0; 128];
        // SAFETY: the buffer has the length given and stays terminated by zero,
        // because the driver writes at most that many characters with the zero.
        unsafe {
            (self.api.device_name)(name.as_mut_ptr(), 127, self.device);
            CStr::from_ptr(name.as_ptr()).to_string_lossy().into_owned()
        }
    }

    pub(crate) fn enter(&self) -> Result<Entered<'_>> {
        // SAFETY: the context lives as long as `self`.
        self.check("use", unsafe { (self.api.push)(self.context) })?;
        Ok(Entered {
            cuda: self,
            _not_send: PhantomData,
        })
    }

    pub(crate) fn check(&self, what: &str, code: c_int) -> Result<()> {
        check(&self.api, what, code)
    }

    /// Waits until the card has done everything it was asked to do.
    pub fn finish(&self) -> Result<()> {
        let _entered = self.enter()?;
        // SAFETY: a context is current.
        self.check("wait for", unsafe { (self.api.synchronize)() })
    }

    pub fn alloc(self: &Arc<Self>, bytes: usize) -> Result<Buffer> {
        ensure!(bytes > 0, "an empty buffer was requested");
        let _entered = self.enter()?;
        let mut address = 0;
        // SAFETY: a context is current and `address` is valid for writing.
        let code = unsafe { (self.api.alloc)(&mut address, bytes) };
        self.check("get memory of", code)?;
        let buffer = Buffer {
            cuda: self.clone(),
            address,
            bytes,
        };
        buffer.clear()?;
        Ok(buffer)
    }

    /// Copies rows inside the memory of the card.
    ///
    /// # Safety
    /// `from` must point to `height` rows of `pitch` bytes that stay valid
    /// during the call.
    pub(crate) unsafe fn copy_rows(
        &self,
        from: DevicePtr,
        pitch: usize,
        to: &Buffer,
        offset: usize,
        width: usize,
        height: usize,
    ) -> Result<()> {
        ensure!(
            width <= pitch && offset + width * height <= to.bytes,
            "the picture does not fit"
        );
        let copy = Copy2d {
            src_x: 0,
            src_y: 0,
            src_type: MEMORY_DEVICE,
            src_host: null_mut(),
            src_device: from,
            src_array: null_mut(),
            src_pitch: pitch,
            dst_x: 0,
            dst_y: 0,
            dst_type: MEMORY_DEVICE,
            dst_host: null_mut(),
            dst_device: to.address + offset as DevicePtr,
            dst_array: null_mut(),
            dst_pitch: width,
            width,
            height,
        };
        let _entered = self.enter()?;
        // SAFETY: the source is valid as promised by the caller, the size of
        // the destination was checked above.
        self.check("copy on", unsafe { (self.api.copy_2d)(&copy) })
    }
}

/// Ends the process at once. The usual end lets libraries clean up, which never
/// finishes when the card does not answer.
pub fn exit_now(code: i32) -> ! {
    unsafe extern "C" {
        fn _exit(code: std::ffi::c_int) -> !;
    }
    // SAFETY: declared as in the C library; it takes no pointers and never returns.
    unsafe { _exit(code) }
}

impl Drop for Cuda {
    fn drop(&mut self) {
        // SAFETY: matches the `primary_retain` in `open`. Everything that uses
        // the context holds an `Arc` of `self`, so nothing is left.
        unsafe { (self.api.primary_release)(self.device) };
    }
}

fn check(api: &CudaApi, what: &str, code: c_int) -> Result<()> {
    if code == 0 {
        return Ok(());
    }
    let mut text = std::ptr::null();
    // SAFETY: `text` is valid for writing. On success it points to a constant
    // of the driver that ends with zero.
    let text = unsafe {
        if (api.error_string)(code, &mut text) == 0 && !text.is_null() {
            CStr::from_ptr(text).to_string_lossy().into_owned()
        } else {
            String::new()
        }
    };
    bail!("cannot {what} the graphics card: {text} (error {code})")
}

/// Memory on the card.
pub struct Buffer {
    pub(crate) cuda: Arc<Cuda>,
    pub(crate) address: DevicePtr,
    bytes: usize,
}

impl Buffer {
    pub fn len(&self) -> usize {
        self.bytes
    }
    pub fn is_empty(&self) -> bool {
        self.bytes == 0
    }

    pub fn clear(&self) -> Result<()> {
        let _entered = self.cuda.enter()?;
        // SAFETY: the buffer has exactly this length.
        let code = unsafe { (self.cuda.api.set)(self.address, 0, self.bytes) };
        self.cuda.check("clear memory of", code)
    }

    /// Copies the start of the buffer to the computer.
    pub fn download(&self, to: &mut [u8]) -> Result<()> {
        ensure!(to.len() <= self.bytes, "the buffer is shorter");
        let _entered = self.cuda.enter()?;
        let target = to.as_mut_ptr().cast::<c_void>();
        // SAFETY: both sides are at least `to.len()` long and any bytes are
        // valid for `u8`.
        let code = unsafe { (self.cuda.api.download)(target, self.address, to.len()) };
        self.cuda.check("read from", code)
    }

    pub fn upload(&self, from: &[u8]) -> Result<()> {
        ensure!(from.len() <= self.bytes, "the buffer is shorter");
        let _entered = self.cuda.enter()?;
        let source = from.as_ptr().cast::<c_void>();
        // SAFETY: both sides are at least `from.len()` long.
        let code = unsafe { (self.cuda.api.upload)(self.address, source, from.len()) };
        self.cuda.check("write to", code)
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        if let Ok(_entered) = self.cuda.enter() {
            // SAFETY: `alloc` returned this address and it is freed only here.
            // The driver waits for work that still uses it.
            unsafe { (self.cuda.api.free)(self.address) };
        }
    }
}
