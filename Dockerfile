# Which language model describes events, see docs/guide.md.
ARG DESCRIBER=small

FROM node:22-trixie-slim AS web
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY web/ ./
RUN npm run build && mkdir /licences \
 && cp node_modules/hls.js/LICENSE /licences/hls.js.txt \
 && cp node_modules/svelte/LICENSE.md /licences/svelte.md \
 && cp node_modules/@fontsource-variable/host-grotesk/LICENSE /licences/host-grotesk.txt

FROM rust:1.100-trixie AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/src/target \
    cargo build --release --locked -p nvr && cp target/release/nvr /

# Turns published weights into the model. Python is used only here.
#
#   docker build --target export -t nvr-export .
#   docker run --rm -v "$PWD/cache:/cache" -v "$PWD/out:/out" nvr-export dfine-n
FROM python:3.13-slim-trixie AS export
RUN pip install --no-cache-dir --index-url https://download.pytorch.org/whl/cpu torch==2.16.0 \
 && pip install --no-cache-dir transformers==5.27.1 onnx==1.24.0 onnxruntime==1.32.0 numpy
COPY models/export.py models/export_search.py /
ENV HF_HUB_OFFLINE=1 HOME=/tmp
ENTRYPOINT ["python", "/export.py"]

# Another model from the list in models/export.py: --build-arg DETECTOR=rfdetr-m
FROM export AS model
ARG DETECTOR=dfine-s
RUN mkdir /out && python /export.py "$DETECTOR" && mv "/out/$DETECTOR-fp16.onnx" /out/detector.onnx

FROM export AS search
RUN --mount=type=cache,target=/cache \
    mkdir /out && python /export_search.py siglip2-b32-256 --ship /search && rm -r /out

FROM export AS details
COPY models/export_details.py /
RUN --mount=type=cache,target=/cache python /export_details.py --ship /details

# ONNX Runtime with the libraries of NVIDIA, checked against known checksums.
FROM python:3.13-slim-trixie AS runtime
ADD --checksum=sha256:cb7df7ee2ca0f962c7ce7c839aeae36223d146a91fb4646d62fb0046f297479f \
    https://github.com/microsoft/onnxruntime/releases/download/v1.26.0/onnxruntime-linux-x64-gpu-1.26.0.tgz /ort.tgz
COPY models/runtime.txt /runtime.txt
RUN --mount=type=cache,target=/root/.cache/pip \
    pip install --no-deps --no-compile --require-hashes --target /nvidia -r /runtime.txt
RUN mkdir -p /runtime /licences/onnxruntime && tar -xzf /ort.tgz && rm /ort.tgz \
 && cd onnxruntime-linux-x64-gpu-1.26.0 && mv LICENSE ThirdPartyNotices.txt /licences/onnxruntime/ \
 && cp lib/libonnxruntime.so.1.26.0 /runtime/libonnxruntime.so \
 && cp lib/libonnxruntime_providers_shared.so lib/libonnxruntime_providers_cuda.so /runtime/ \
 && mv /nvidia/nvidia/*/lib/*.so* /runtime/ \
 && cd /nvidia && find *.dist-info -iname '*licen*' -type f -exec cp --parents {} /licences/ \; \
 && [ "$(ls -d /licences/nvidia_* | wc -l)" -eq 5 ] \
 && rm -f /runtime/libcufftw.so* /runtime/libnvblas.so*

# Measures models with the same runtime, see models/evaluate.py.
FROM python:3.13-slim-trixie AS evaluate
RUN pip install --no-cache-dir onnxruntime-gpu==1.26.0 pycocotools==2.0.11 tokenizers==0.22.2 pillow numpy
COPY --from=runtime /runtime /usr/lib/onnxruntime
COPY models/evaluate.py models/evaluate_search.py /
ENV LD_LIBRARY_PATH=/usr/lib/onnxruntime HOME=/tmp
ENTRYPOINT ["python", "/evaluate.py"]

FROM debian:trixie-slim AS nvr
COPY --from=build /nvr /usr/local/bin/nvr
COPY --from=web /web/dist /usr/share/nvr/web
COPY LICENSE THIRD_PARTY.md /usr/share/doc/nvr/
COPY --from=web /licences /usr/share/doc/nvr/licences
# A new volume takes over these rights, whichever user the containers run as.
RUN mkdir -m 1777 /go2rtc
# Otherwise the C library keeps memory for each thread after it is no longer needed: half of what recording takes, and in
# the analysis the 350 MB of the model for questions.
ENV MALLOC_ARENA_MAX=2 MALLOC_MMAP_THRESHOLD_=1048576 MALLOC_TRIM_THRESHOLD_=1048576
USER 1000:1000
ENTRYPOINT ["nvr"]

# The same program with everything the analysis needs on top, about 4 GB.
FROM nvr AS analyze
USER root
COPY --from=runtime /licences /usr/share/doc/nvr/licences
COPY --from=runtime /runtime /usr/lib/onnxruntime
RUN echo /usr/lib/onnxruntime > /etc/ld.so.conf.d/onnxruntime.conf && ldconfig
COPY --from=model /out/detector.onnx /usr/share/nvr/models/detector.onnx
COPY --from=search /search /usr/share/nvr/models/search
COPY --from=details /details /usr/share/nvr/models/details
# The root directory is read-only, so there is no place for a cache.
ENV CUDA_CACHE_DISABLE=1
USER 1000:1000

# A small language model that understands pictures, and a server for it. Vulkan
# instead of CUDA, because it works with older drivers and with other cards.
FROM scratch AS describer-small
ADD --checksum=sha256:aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223 \
    https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/f6d5376be1edb4d416d56da11e5397a961aca8ae/Qwen3.5-2B-Q4_K_M.gguf /model.gguf
ADD --checksum=sha256:7035e9cb8d7c6a9681d07eef9a364783e86ea4cd73faab2eabb4f43a101830c7 \
    https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/f6d5376be1edb4d416d56da11e5397a961aca8ae/mmproj-F16.gguf /eyes.gguf

FROM scratch AS describer-medium
ADD --checksum=sha256:66358cb18bb6b3b1b6675aa412c7a88ef01d228f481184d13668e5201c730a0a \
    https://huggingface.co/Qwen/Qwen3-VL-4B-Instruct-GGUF/resolve/1cd86afb9a95c410a6038ab3b40d8b578c892266/Qwen3VL-4B-Instruct-Q4_K_M.gguf /model.gguf
ADD --checksum=sha256:256f3a43bd4205ffef48d6b92715e1e70b5b0e9aef06522584967513a9985331 \
    https://huggingface.co/Qwen/Qwen3-VL-4B-Instruct-GGUF/resolve/1cd86afb9a95c410a6038ab3b40d8b578c892266/mmproj-Qwen3VL-4B-Instruct-F16.gguf /eyes.gguf

FROM describer-${DESCRIBER} AS language-model

FROM ghcr.io/ggml-org/llama.cpp:server-vulkan@sha256:e8f0879397e12dc1e8d8c7d96cdff76fcbbe2b6ceb440572ed6d7450cfadba1d AS describe
# The container toolkit of NVIDIA brings the driver, but not always this file. The
# usual library for windows does not work without a screen.
RUN echo '{"file_format_version":"1.0.0","ICD":{"library_path":"libEGL_nvidia.so.0","api_version":"1.3.0"}}' \
    > /usr/share/vulkan/icd.d/nvidia_egl.json
COPY --from=language-model --chmod=644 / /models/
# The one of the original image asks port 8080, where something else listens.
HEALTHCHECK --interval=30s --start-period=60s CMD ["curl", "-fsS", "http://127.0.0.1:8081/health"]
ENTRYPOINT ["/app/llama-server"]
CMD ["--host", "127.0.0.1", "--port", "8081", "--model", "/models/model.gguf", "--mmproj", "/models/eyes.gguf", \
     "--ctx-size", "4096", "--parallel", "1", "--cache-ram", "0", "--gpu-layers", "99", "--fit", "off", "--no-ui"]

# Built when no other target is chosen.
FROM nvr
