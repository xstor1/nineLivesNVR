//! Runs a detection model with ONNX Runtime on pictures that stay on the card.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context as _, Result, anyhow, ensure};
use ort::environment::Environment;
use ort::ep::{self, ArenaExtendStrategy, cuda::ConvAlgorithmSearch};
use ort::memory::{AllocationDevice, AllocatorType, MemoryInfo, MemoryType};
use ort::session::Session;
use ort::value::{Shape, Tensor as Value, TensorRefMut};

use crate::cuda::Cuda;
use crate::kernels::Tensor;

/// ONNX Runtime. Exactly one may exist in a process.
pub struct Runtime(Environment);

impl Runtime {
    /// Loads the library, for example `/opt/onnxruntime/libonnxruntime.so`.
    pub fn load(library: &Path) -> Result<Self> {
        let builder = ort::init_from(library)
            .map_err(|e| anyhow!("cannot load {}: {e}", library.display()))?;
        Ok(Self(builder.with_telemetry(false).build()?))
    }
}

pub struct Model {
    session: Session,
    cuda: Arc<Cuda>,
    facts: String,
}

/// Numbers from the model for each picture of a batch.
pub struct Outputs {
    /// `[pictures, candidates, classes]`, from 0 to 1.
    pub scores: Vec<f32>,
    /// `[pictures, candidates, 4]`: centre x and y, width and height, relative
    /// to the picture.
    pub boxes: Vec<f32>,
    pub candidates: usize,
    pub classes: usize,
}

impl Model {
    pub fn load(runtime: &Runtime, cuda: &Arc<Cuda>, file: &Path) -> Result<Self> {
        let provider = ep::CUDA::default()
            .with_device_id(0)
            // Grow by what is needed, not to the next power of two.
            .with_arena_extend_strategy(ArenaExtendStrategy::SameAsRequested)
            .with_conv_algorithm_search(ConvAlgorithmSearch::Heuristic)
            .with_conv_max_workspace(false)
            .build()
            // Running on the processor instead would be far too slow to notice late.
            .error_on_failure();
        let recover = |e: ort::Error<ort::session::builder::SessionBuilder>| anyhow!("{e}");
        let session = Session::builder(&runtime.0)?
            .with_execution_providers([provider])
            .map_err(recover)?
            .with_intra_threads(1)
            .map_err(recover)?
            .with_intra_op_spinning(false)
            .map_err(recover)?
            // Otherwise the second run takes all its memory again as one piece, and
            // the pieces of the first run stay unused on the card.
            .with_memory_pattern(false)
            .map_err(recover)?
            .commit_from_file(file)
            .with_context(|| format!("cannot use the model {}", file.display()))?;
        let facts = session
            .metadata()?
            .custom("nvr")
            .context("the model was not exported for nvr, see models/")?;
        Ok(Self {
            session,
            cuda: cuda.clone(),
            facts,
        })
    }

    /// Description written by `models/export.py`, in JSON.
    pub fn facts(&self) -> &str {
        &self.facts
    }

    /// Runs the model on all pictures of the tensor.
    ///
    /// Always use a model with the same number of pictures. ONNX Runtime plans
    /// the work again whenever it changes, which took 250 ms instead of 10 ms
    /// with version 1.26 on an RTX 2060 Super.
    pub fn run(&mut self, tensor: &mut Tensor) -> Result<Outputs> {
        // The tensor is filled by programs that may still be running.
        self.cuda.finish()?;
        let card = MemoryInfo::new(
            AllocationDevice::CUDA,
            0,
            AllocatorType::Device,
            MemoryType::Default,
        )?;
        let (count, size) = (tensor.batch as i64, tensor.size as i64);
        let address = tensor.buffer.address as usize as *mut _;
        // SAFETY: the address belongs to this card and to a buffer of
        // exactly this shape. The tensor is borrowed for the
        // whole function and the value ends with it.
        let input = unsafe {
            TensorRefMut::<f32>::from_raw(card, address, Shape::new([count, 3, size, size]))?
        };
        // Uses the pictures where they are and returns the results in the memory
        // of the computer. `IoBinding` of ort 2.0.0-rc.15 would copy them first
        // and blocks itself while doing so.
        let outputs = self.session.run(ort::inputs!["images" => input])?;
        let (shape, scores) = outputs["scores"].try_extract_tensor::<f32>()?;
        let (box_shape, boxes) = outputs["boxes"].try_extract_tensor::<f32>()?;
        let &[n, candidates, classes] = &**shape else {
            anyhow::bail!("the model gives scores of shape {shape:?}");
        };
        ensure!(
            n == count && **box_shape == [n, candidates, 4],
            "the model gives boxes of shape {box_shape:?}"
        );
        Ok(Outputs {
            scores: scores.to_vec(),
            boxes: boxes.to_vec(),
            candidates: candidates as usize,
            classes: classes as usize,
        })
    }
}

/// A model that runs on the processor and gives one row of numbers for each
/// thing it is asked about. For work that is rare and does not hurry.
pub struct PlainModel {
    session: Session,
    facts: String,
}

impl PlainModel {
    pub fn load(runtime: &Runtime, file: &Path, threads: usize) -> Result<Self> {
        let recover = |e: ort::Error<ort::session::builder::SessionBuilder>| anyhow!("{e}");
        let session = Session::builder(&runtime.0)?
            .with_intra_threads(threads)
            .map_err(recover)?
            .with_intra_op_spinning(false)
            .map_err(recover)?
            .commit_from_file(file)
            .with_context(|| format!("cannot use the model {}", file.display()))?;
        let facts = session
            .metadata()?
            .custom("nvr")
            .context("the model was not exported for nvr, see models/")?;
        Ok(Self { session, facts })
    }

    /// Description written by the export, in JSON.
    pub fn facts(&self) -> &str {
        &self.facts
    }

    /// Takes the only input of the model and returns its only output.
    pub fn run(&mut self, shape: &[i64], numbers: Vec<f32>) -> Result<Vec<f32>> {
        let input = Value::from_array((Shape::new(shape.iter().copied()), numbers))?;
        let outputs = self.session.run(ort::inputs![input])?;
        let (_, numbers) = outputs[0].try_extract_tensor::<f32>()?;
        Ok(numbers.to_vec())
    }

    /// The same for a model with several outputs, in its order.
    pub fn run_all(&mut self, shape: &[i64], numbers: Vec<f32>) -> Result<Vec<Vec<f32>>> {
        let input = Value::from_array((Shape::new(shape.iter().copied()), numbers))?;
        let outputs = self.session.run(ort::inputs![input])?;
        let mut all = Vec::with_capacity(outputs.len());
        for (_, output) in &outputs {
            all.push(output.try_extract_tensor::<f32>()?.1.to_vec());
        }
        Ok(all)
    }
}
