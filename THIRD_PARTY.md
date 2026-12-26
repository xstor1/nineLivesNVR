# Third-party components

## Test environment (not shipped with the product)

| Component | Licence | Use |
|---|---|---|
| [MediaMTX](https://github.com/bluenviron/mediamtx) | MIT | simulated RTSP cameras |
| FFmpeg (Debian build) | GPL-2.0-or-later | preparing clips, publishing, reference recorder; run as a separate program |
| libfaketime | GPL-2.0-only | clock-step fault, preloaded into the reference recorder only |
| [MEVA dataset](https://mevadata.org) clips | CC BY 4.0 | source video, downloaded by script |

MEVA attribution: "Multiview Extended Video with Activities" (MEVA) dataset by Kitware Inc. and the
Intelligence Advanced Research Projects Activity (IARPA), CC BY 4.0. Clips are cut, rescaled and re-encoded.
The pictures in `docs/images` show them, too.

## Shipped programs

| Component | Licence | Use |
|---|---|---|
| [go2rtc](https://github.com/AlexxIT/go2rtc) 1.11 | MIT | live view; a separate process in its own container, unchanged |
| [llama.cpp](https://github.com/ggml-org/llama.cpp) | MIT | server for the language model; its ready image for Vulkan (Ubuntu), only in the image `nvr-describe` |
| Debian 13 base image | various | container image |

## Web pages

| Component | Licence | Use |
|---|---|---|
| [Svelte](https://svelte.dev) | MIT | compiled into the pages |
| [hls.js](https://github.com/video-dev/hls.js) | Apache-2.0 | playback of recordings |
| [Host Grotesk](https://github.com/Element-Type/HostGrotesk) | OFL-1.1 | font, packaged by Fontsource, served by `nvr api` itself |

Vite, TypeScript and svelte-check are used only to build them. The licence texts of what is shipped are
in `/usr/share/doc/nvr` of the image.

## Rust crates

| Component | Licence | Use |
|---|---|---|
| [retina](https://github.com/scottlamb/retina) | MIT or Apache-2.0 | receiving RTSP |
| [h264-reader](https://github.com/dholroyd/h264-reader) | MIT or Apache-2.0 | comparing the parameters of video |
| tokio, tokio-tungstenite, futures | MIT (or Apache-2.0) | networking |
| [rumqttc](https://github.com/bytebeamio/rumqtt) | Apache-2.0 | MQTT |
| rustls, tokio-rustls | MIT or Apache-2.0 | HTTPS for messages, encrypted MQTT |
| [aws-lc-rs](https://github.com/aws/aws-lc-rs) | ISC, Apache-2.0, MIT and BSD-3-Clause | cryptography for HTTPS, checking passkeys |
| webpki-roots | CDLA-Permissive-2.0 | list of certificate authorities by Mozilla |
| roxmltree, http-auth, sha1 | MIT or Apache-2.0 | ONVIF |
| axum, tower, tower-http | MIT | web server |
| [ort](https://github.com/pykeio/ort) 2.0.0-rc.15 | MIT or Apache-2.0 | interface to ONNX Runtime |
| [ureq](https://github.com/algesten/ureq) | MIT or Apache-2.0 | sending messages, asking the language model |
| [rustix](https://github.com/bytecodealliance/rustix) | Apache-2.0 or MIT | waiting for a question |
| [zune-jpeg](https://github.com/etemesi254/zune-image) | MIT, Apache-2.0 or Zlib | reading thumbnails for searching |
| libloading | ISC | loading the libraries of the graphics card |
| [nvml-wrapper](https://github.com/rust-nvml/nvml-wrapper) | MIT or Apache-2.0 | asking how busy the graphics card is |
| [jpeg-encoder](https://github.com/vstroebel/jpeg-encoder) | (MIT or Apache-2.0) and IJG | thumbnails |
| rusqlite with bundled SQLite | MIT; SQLite is in the public domain | index |
| argon2, getrandom, base64, sha2 | MIT or Apache-2.0 | passwords and sessions |
| hmac, sha1 | MIT or Apache-2.0 | codes from the phone at a login |
| data-encoding, qrcodegen | MIT | the same, to show the key to the phone |
| serde, serde_json, serde-saphyr, toml, clap, jiff (MIT or Unlicense), url, anyhow, tracing | MIT or Apache-2.0 | configuration, time, errors, logging |

The full list with exact versions is in `Cargo.lock`; `deny.toml` enforces the licences in CI.

This software is based in part on the work of the Independent JPEG Group.

## Graphics card

| Component | Licence | Use |
|---|---|---|
| [nv-codec-headers](https://github.com/FFmpeg/nv-codec-headers) | MIT | source of the declarations in `crates/gpu/src/sys.rs` |
| [ONNX Runtime](https://github.com/microsoft/onnxruntime) 1.26 | MIT | running the model; only in the image `nvr-analyze` |
| NVIDIA cuDNN, cuBLAS, cuFFT, cuRAND, CUDA runtime | [NVIDIA licences](https://docs.nvidia.com/cuda/eula/index.html), not open source | needed by ONNX Runtime; downloaded from PyPI when the image is built, not part of this repository |

The licence texts are in `/usr/share/doc/nvr/licences` of the image. Who passes a built `nvr-analyze` image on to
others has to follow the terms of NVIDIA for redistribution.

## Models

| Model | Licence | Data it was trained on |
|---|---|---|
| [D-FINE-S](https://huggingface.co/ustc-community/dfine-small-coco), COCO only ([D-FINE](https://github.com/Peterande/D-FINE)) | Apache-2.0 | COCO 2017 |
| [RF-DETR](https://huggingface.co/Roboflow/rf-detr-medium) Small, Medium and Large, only if chosen when the image is built ([RF-DETR](https://github.com/roboflow/rf-detr)) | Apache-2.0 | COCO 2017; pretrained on Objects365 according to [the paper](https://arxiv.org/abs/2511.09554) |
| [SigLIP 2](https://huggingface.co/collections/google/siglip2-67b5dcef38c175486e240107) base, with its tokenizer | Apache-2.0 | WebLI, a collection of Google that is not public |
| [RT-DETRv2-R18 for number plates](https://huggingface.co/Topurrra/rtdetr-license-plate-detection-onnx) | Apache-2.0 | Open Images (pictures CC BY 2.0, annotations CC BY 4.0) |
| [fast-plate-ocr](https://github.com/ankandrew/fast-plate-ocr) cct-xs v2 | MIT; its author puts no restrictions on the weights | not published in detail |
| [YuNet](https://github.com/opencv/opencv_zoo/tree/main/models/face_detection_yunet) | MIT | WIDER FACE, according to [its training program](https://github.com/ShiqiYu/libfacedetection.train) |
| [SFace](https://github.com/opencv/opencv_zoo/tree/main/models/face_recognition_sface) | Apache-2.0 | [the paper](https://arxiv.org/abs/2205.12010) names CASIA-WebFace, VGGFace2 and MS-Celeb-1M; which of them this file comes from is not stated |
| [Youtu ReID](https://github.com/opencv/opencv_zoo/tree/main/models/person_reid_youtureid) by Tencent | Apache-2.0 | not published |
| [DINOv2-small for animals](https://huggingface.co/AvitoTech/DINO-v2-small-for-animal-identification) by AvitoTech, from [DINOv2](https://github.com/facebookresearch/dinov2) of Meta | Apache-2.0 | its page names PetFace, which is a set for research, Dogs-World, LCW and pictures collected from the web |
| [Qwen3-VL-4B](https://huggingface.co/Qwen/Qwen3-VL-4B-Instruct-GGUF), only if chosen when the image is built, with 4 bits by its authors | Apache-2.0 | not published in detail |
| [Qwen3.5-2B](https://huggingface.co/Qwen/Qwen3.5-2B), [quantised](https://huggingface.co/unsloth/Qwen3.5-2B-GGUF) to 4 bits by Unsloth | Apache-2.0 | not published in detail |

The weights are downloaded and converted when the image is built (`models/export.py`, `models/export_search.py`, `models/export_details.py`); the
repository contains none.
Python, PyTorch, Transformers and ONNX are used only for that. See [ADR 0003](docs/adr/0003-detection-model.md).

The average of the faces in the pictures of [COCO](https://cocodataset.org), 128 numbers, is part of the program
(`crates/recognise/src/common.rs`); no picture and no single face is. COCO val2017 is used to measure the accuracy (annotations CC BY 4.0; the pictures belong
to their authors on Flickr). It is downloaded separately and not part of the repository.
[Crossmodal-3600](https://google.github.io/crossmodal-3600/) (CC BY 4.0, pictures from Open Images under CC BY 2.0) is
used in the same way to choose the model for searching. The European photographs of
[OpenALPR's benchmark](https://github.com/openalpr/benchmarks) (AGPL-3.0) and
[Labelled Faces in the Wild](https://vis-www.cs.umass.edu/lfw/) are used in the same way to measure number plates and
faces.
