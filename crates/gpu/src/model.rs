//! Runs a detection model with ONNX Runtime on pictures that stay on the card.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context as _, Result, anyhow, ensure};
use ort::environment::Environment;
use ort::ep::{self, ArenaExtendStrategy, cuda::ConvAlgorithmSearch};
use ort::memory::{AllocationDevice, AllocatorType, MemoryInfo, MemoryType};
use ort::session::Session;
use ort::value::{Shape, TensorRefMut};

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

    /// Runs the model on the first `count` pictures of the tensor.
    pub fn run(&mut self, tensor: &mut Tensor, count: usize) -> Result<Outputs> {
        ensure!(
            count > 0 && count <= tensor.batch,
            "wrong number of pictures"
        );
        // The tensor is filled by programs that may still be running.
        self.cuda.finish()?;
        let (card, computer) = (
            MemoryInfo::new(
                AllocationDevice::CUDA,
                0,
                AllocatorType::Device,
                MemoryType::Default,
            )?,
            MemoryInfo::new(
                AllocationDevice::CPU,
                0,
                AllocatorType::Device,
                MemoryType::CPUOutput,
            )?,
        );
        let size = tensor.size as i64;
        let address = tensor.buffer.address as usize as *mut _;
        // SAFETY: the address belongs to this card and to a buffer with at
        // least `count` pictures of this shape. The tensor is borrowed for the
        // whole function and the value and the binding end with it.
        let input = unsafe {
            TensorRefMut::<f32>::from_raw(card, address, Shape::new([count as i64, 3, size, size]))?
        };
        let mut binding = self.session.create_binding()?;
        binding.bind_input("images", &*input)?;
        binding.bind_output_to_device("scores", &computer)?;
        binding.bind_output_to_device("boxes", &computer)?;
        let outputs = self.session.run_binding(&binding)?;
        let (shape, scores) = outputs["scores"].try_extract_tensor::<f32>()?;
        let (box_shape, boxes) = outputs["boxes"].try_extract_tensor::<f32>()?;
        let &[n, candidates, classes] = &**shape else {
            anyhow::bail!("the model gives scores of shape {shape:?}");
        };
        ensure!(
            n == count as i64 && **box_shape == [n, candidates, 4],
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
