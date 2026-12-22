//! Small programs for the card: preparing pictures for a model and measuring
//! motion. Their source is `kernels/kernels.cu`.

use std::ffi::{CStr, c_int, c_uint, c_void};
use std::ptr::null_mut;
use std::sync::Arc;

use anyhow::{Result, ensure};

use crate::cuda::{Buffer, Cuda};
use crate::decode::{Colour, Image};
use crate::sys::{DevicePtr, Handle};

const PTX: &CStr = {
    // The driver expects text that ends with zero.
    let text = concat!(include_str!("../kernels/kernels.ptx"), "\0");
    match CStr::from_bytes_with_nul(text.as_bytes()) {
        Ok(text) => text,
        Err(_) => panic!("kernels.ptx contains a zero"),
    }
};

/// Edge of a motion cell in pixels.
pub const CELL: usize = 16;
/// Edge of the blocks that are compared; a cell has 4 x 4 of them.
const BLOCK: usize = 4;
/// Blocks of one cell, the highest value of [`Motion::update`].
const BLOCKS_PER_CELL: u8 = 16;

/// Colours are 0 to 1; the model gets `(value - mean) / deviation`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Normalisation {
    pub mean: [f32; 3],
    pub deviation: [f32; 3],
}

impl Normalisation {
    pub const NONE: Self = Self {
        mean: [0.0; 3],
        deviation: [1.0; 3],
    };
    /// Statistics of ImageNet, used by many models.
    pub const IMAGENET: Self = Self {
        mean: [0.485, 0.456, 0.406],
        deviation: [0.229, 0.224, 0.225],
    };
}

/// Same layout as `Conversion` in kernels.cu: only 32-bit floats.
#[repr(C)]
struct Conversion {
    luma_scale: f32,
    luma_offset: f32,
    chroma_scale: f32,
    red_v: f32,
    green_u: f32,
    green_v: f32,
    blue_u: f32,
    mean: [f32; 3],
    scale: [f32; 3],
}

impl Conversion {
    fn new(colour: Colour, normalisation: Normalisation) -> Self {
        let Colour { red, blue, .. } = colour;
        let green = 1.0 - red - blue;
        let (luma_scale, luma_offset, chroma_scale) = if colour.full_range {
            (1.0 / 255.0, 0.0, 1.0 / 255.0)
        } else {
            (1.0 / 219.0, 16.0, 1.0 / 224.0)
        };
        Self {
            luma_scale,
            luma_offset,
            chroma_scale,
            red_v: 2.0 * (1.0 - red),
            green_u: 2.0 * (1.0 - blue) * blue / green,
            green_v: 2.0 * (1.0 - red) * red / green,
            blue_u: 2.0 * (1.0 - blue),
            mean: normalisation.mean,
            scale: normalisation.deviation.map(|d| 1.0 / d),
        }
    }
}

/// Pictures in the form models take: 32-bit floats, `[batch, 3, size, size]`.
pub struct Tensor {
    pub(crate) buffer: Buffer,
    pub size: usize,
    pub batch: usize,
}

impl Tensor {
    pub fn new(cuda: &Arc<Cuda>, batch: usize, size: usize) -> Result<Self> {
        Ok(Self {
            buffer: cuda.alloc(batch * Self::picture_bytes(size))?,
            size,
            batch,
        })
    }
    fn picture_bytes(size: usize) -> usize {
        3 * size * size * size_of::<f32>()
    }
    pub fn download(&self) -> Result<Vec<f32>> {
        let mut bytes = vec![0; self.buffer.len()];
        self.buffer.download(&mut bytes)?;
        let (values, _) = bytes.as_chunks();
        Ok(values.iter().map(|b| f32::from_le_bytes(*b)).collect())
    }
}

/// What a camera looked like recently, to compare the next picture with.
pub struct Motion {
    background: Buffer,
    cells: Buffer,
    size: (usize, usize),
    empty: bool,
}

impl Motion {
    pub fn new(cuda: &Arc<Cuda>, width: usize, height: usize) -> Result<Self> {
        let (columns, rows) = Self::grid(width, height);
        Ok(Self {
            background: cuda.alloc(width / BLOCK * (height / BLOCK) * size_of::<f32>())?,
            cells: cuda.alloc(columns * rows * size_of::<c_int>())?,
            size: (width, height),
            empty: true,
        })
    }

    /// Columns and rows of cells. The last ones may be cut off.
    pub fn grid(width: usize, height: usize) -> (usize, usize) {
        (width.div_ceil(CELL), height.div_ceil(CELL))
    }
    pub fn size(&self) -> (usize, usize) {
        self.size
    }

    /// Takes the next picture as the new background.
    pub fn forget(&mut self) {
        self.empty = true;
    }

    /// Returns row by row how much of each cell changed, from 0 to 16.
    ///
    /// `follow` is how fast the background takes over changes, from 0 to 1.
    /// `threshold` is the smallest change of brightness (0 to 255) that counts.
    pub fn update(
        &mut self,
        kernels: &Kernels,
        image: &Image,
        follow: f32,
        threshold: f32,
    ) -> Result<Vec<u8>> {
        ensure!(
            self.size == (image.width, image.height),
            "the picture has another size than the background"
        );
        let (columns, rows) = Self::grid(image.width, image.height);
        self.cells.clear()?;
        let follow = if self.empty { 1.0 } else { follow };
        let input = image.buffer()?;
        let size = [image.width as c_int, image.height as c_int];
        let columns_arg = columns as c_int;
        // SAFETY: the arguments match `motion` in kernels.cu in number, order
        // and type. It writes to `cells` and `background` only inside the sizes
        // they were made with and reads the brightness of the picture, whose
        // size was compared above. All buffers outlive the launch, because the
        // download below waits for it.
        unsafe {
            kernels.launch(
                kernels.motion,
                (image.width / BLOCK, image.height / BLOCK),
                &mut [
                    argument(&self.cells.address),
                    argument(&columns_arg),
                    argument(&self.background.address),
                    argument(&input.address),
                    argument(&size[0]),
                    argument(&size[1]),
                    argument(&follow),
                    argument(&threshold),
                ],
            )?;
        }
        let mut bytes = vec![0; columns * rows * size_of::<c_int>()];
        self.cells.download(&mut bytes)?;
        if std::mem::take(&mut self.empty) {
            // There was nothing to compare with.
            return Ok(vec![0; columns * rows]);
        }
        // Little endian, and values never exceed 16.
        let (cells, _) = bytes.as_chunks::<{ size_of::<c_int>() }>();
        Ok(cells.iter().map(|c| c[0].min(BLOCKS_PER_CELL)).collect())
    }
}

fn argument<T>(value: &T) -> *mut c_void {
    (&raw const *value).cast_mut().cast()
}

pub struct Kernels {
    cuda: Arc<Cuda>,
    module: Handle,
    to_tensor: Handle,
    motion: Handle,
}

// SAFETY: the handles belong to the context, not to a thread, and launching a
// kernel is thread-safe.
unsafe impl Send for Kernels {}
// SAFETY: as above.
unsafe impl Sync for Kernels {}

impl Kernels {
    pub fn load(cuda: &Arc<Cuda>) -> Result<Self> {
        let _entered = cuda.enter()?;
        let mut module = null_mut();
        // SAFETY: a context is current and the text ends with zero.
        let code = unsafe { (cuda.api.module_load)(&mut module, PTX.as_ptr().cast()) };
        cuda.check("load programs to", code)?;
        let mut kernels = Self {
            cuda: cuda.clone(),
            module,
            to_tensor: null_mut(),
            motion: null_mut(),
        };
        for (function, name) in [
            (&mut kernels.to_tensor, c"to_tensor"),
            (&mut kernels.motion, c"motion"),
        ] {
            // SAFETY: the module is loaded and both pointers are valid.
            let code = unsafe { (cuda.api.module_function)(function, module, name.as_ptr()) };
            cuda.check("find a program on", code)?;
        }
        Ok(kernels)
    }

    /// Starts one thread on the card per item of `grid`.
    ///
    /// # Safety
    /// `arguments` must point to values that match the parameters of the
    /// kernel, and the kernel must stay inside the buffers they refer to.
    unsafe fn launch(
        &self,
        kernel: Handle,
        grid: (usize, usize),
        arguments: &mut [*mut c_void],
    ) -> Result<()> {
        const GROUP: usize = 8;
        let groups = |n: usize| c_uint::try_from(n.div_ceil(GROUP));
        let (x, y) = (groups(grid.0)?, groups(grid.1)?);
        let group = GROUP as c_uint;
        let _entered = self.cuda.enter()?;
        // SAFETY: a context is current; the driver copies the arguments before
        // it returns. The rest was promised by the caller.
        let code = unsafe {
            (self.cuda.api.launch)(
                kernel,
                x,
                y,
                1,
                group,
                group,
                1,
                0,
                null_mut(),
                arguments.as_mut_ptr(),
                null_mut(),
            )
        };
        self.cuda.check("start a program on", code)
    }

    /// Converts a picture to the colours, size and range a model expects and
    /// puts it in the given place of the batch. The picture is stretched.
    ///
    /// The card works on it after this returns. Keep the picture until
    /// [`Cuda::finish`] or a download has waited for that.
    pub fn to_tensor(
        &self,
        image: &Image,
        tensor: &mut Tensor,
        place: usize,
        normalisation: Normalisation,
    ) -> Result<()> {
        ensure!(place < tensor.batch, "the batch is full");
        let offset = place * Tensor::picture_bytes(tensor.size);
        let out = tensor.buffer.address + offset as DevicePtr;
        let size = tensor.size as c_int;
        let (width, height) = (image.width as c_int, image.height as c_int);
        let conversion = Conversion::new(image.colour, normalisation);
        let input = image.buffer()?;
        // SAFETY: the arguments match `to_tensor` in kernels.cu. It writes one
        // picture of the tensor, which lies inside as checked above, and reads
        // only inside the picture. A buffer that is freed too early is not a
        // danger to memory: freeing waits for running work, and buffers of a
        // pool stay allocated.
        unsafe {
            self.launch(
                self.to_tensor,
                (tensor.size, tensor.size),
                &mut [
                    argument(&out),
                    argument(&size),
                    argument(&input.address),
                    argument(&width),
                    argument(&height),
                    argument(&conversion),
                ],
            )
        }
    }
}

impl Drop for Kernels {
    fn drop(&mut self) {
        if let Ok(_entered) = self.cuda.enter() {
            // SAFETY: the module was loaded once and nothing uses it any more.
            unsafe { (self.cuda.api.module_unload)(self.module) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_follow_the_standards() {
        let c = Conversion::new(Colour::BT601, Normalisation::NONE);
        let close = |a: f32, b: f32| (a - b).abs() < 0.001;
        // Factors printed in ITU-R BT.601, for signals without a range limit.
        assert!(close(c.red_v, 1.402) && close(c.blue_u, 1.772));
        assert!(close(c.green_u, 0.3441) && close(c.green_v, 0.7141));
        assert!(close((235.0 - c.luma_offset) * c.luma_scale, 1.0));
    }

    #[test]
    fn cells_cover_the_whole_picture() {
        assert_eq!(Motion::grid(640, 480), (40, 30));
        assert_eq!(Motion::grid(640, 360), (40, 23));
    }
}
