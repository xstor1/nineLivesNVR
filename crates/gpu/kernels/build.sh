#!/bin/sh
# Translates kernels.cu to PTX, which the driver compiles for its card.
# The result is kept in the repository, so building nvr needs no clang.
set -eu
cd "$(dirname "$0")"
${CLANG:-clang} -x cuda --cuda-device-only -nogpuinc -nogpulib --cuda-gpu-arch=sm_60 \
    -ffp-contract=fast -O3 -S -Wall -Werror -Wno-unused-function kernels.cu -o kernels.ptx
