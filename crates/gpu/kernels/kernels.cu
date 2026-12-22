// Small programs for the graphics card, translated to kernels.ptx by build.sh.
// They need no CUDA toolkit, only clang.

#define KERNEL extern "C" __attribute__((global)) void
#define GPU static __attribute__((device)) inline

typedef unsigned char u8;

GPU int column() { return __nvvm_read_ptx_sreg_ctaid_x() * __nvvm_read_ptx_sreg_ntid_x() + __nvvm_read_ptx_sreg_tid_x(); }
GPU int row() { return __nvvm_read_ptx_sreg_ctaid_y() * __nvvm_read_ptx_sreg_ntid_y() + __nvvm_read_ptx_sreg_tid_y(); }
GPU int clamp(int v, int low, int high) { return v < low ? low : v > high ? high : v; }
GPU float limit(float v) { return v < 0.f ? 0.f : v > 1.f ? 1.f : v; }
GPU float positive(float v) { return v < 0.f ? 0.f : v; }

struct Conversion {
    // Colour, see `Colour` in decode.rs.
    float luma_scale, luma_offset, chroma_scale;
    float red_v, green_u, green_v, blue_u;
    // Normalisation expected by the model.
    float mean[3], scale[3];
};

// Weighted average around (x, y) of one plane. The weight falls linearly with
// the distance and reaches as far as one pixel of the result, so nothing
// between pixels is skipped when a picture gets smaller.
GPU float sample(const u8 *plane, int pitch, int width, int height, int step, float x, float y, float reach_x, float reach_y)
{
    int x0 = __nvvm_floor_f(x - reach_x) + 1.f, x1 = __nvvm_ceil_f(x + reach_x) - 1.f;
    int y0 = __nvvm_floor_f(y - reach_y) + 1.f, y1 = __nvvm_ceil_f(y + reach_y) - 1.f;
    float sum = 0.f, weights = 0.f;
    for (int j = y0; j <= y1; j++) {
        float wy = positive(1.f - __nvvm_fabs_f(j - y) / reach_y);
        const u8 *line = plane + clamp(j, 0, height - 1) * pitch;
        for (int i = x0; i <= x1; i++) {
            float w = wy * positive(1.f - __nvvm_fabs_f(i - x) / reach_x);
            sum += w * line[clamp(i, 0, width - 1) * step];
            weights += w;
        }
    }
    return weights > 0.f ? sum / weights : 0.f;
}

// NV12 picture to a `size` x `size` tensor: planes of red, green and blue.
KERNEL to_tensor(float *out, int size, const u8 *in, int width, int height, const Conversion c)
{
    int px = column(), py = row();
    if (px >= size || py >= size) return;
    float sx = (float)width / size, sy = (float)height / size;
    float x = (px + .5f) * sx - .5f, y = (py + .5f) * sy - .5f;
    float rx = sx > 1.f ? sx : 1.f, ry = sy > 1.f ? sy : 1.f;
    float luma = sample(in, width, width, height, 1, x, y, rx, ry);
    const u8 *chroma = in + width * height;
    float cx = (x + .5f) * .5f - .5f, cy = (y + .5f) * .5f - .5f;
    float cr = rx * .5f > 1.f ? rx * .5f : 1.f, cs = ry * .5f > 1.f ? ry * .5f : 1.f;
    float u = sample(chroma, width, width / 2, height / 2, 2, cx, cy, cr, cs) - 128.f;
    float v = sample(chroma + 1, width, width / 2, height / 2, 2, cx, cy, cr, cs) - 128.f;
    luma = (luma - c.luma_offset) * c.luma_scale;
    u *= c.chroma_scale;
    v *= c.chroma_scale;
    float rgb[3] = {limit(luma + c.red_v * v), limit(luma - c.green_u * u - c.green_v * v), limit(luma + c.blue_u * u)};
    for (int i = 0; i < 3; i++)
        out[(i * size + py) * size + px] = (rgb[i] - c.mean[i]) * c.scale[i];
}

// Compares blocks of 4 x 4 pixels with a slowly following background and
// counts per cell of 4 x 4 blocks how many differ.
KERNEL motion(int *cells, int cell_columns, float *background, const u8 *in, int width, int height, float follow, float threshold)
{
    int bx = column(), by = row(), columns = width / 4;
    if (bx >= columns || by >= height / 4) return;
    int sum = 0;
    for (int j = 0; j < 4; j++)
        for (int i = 0; i < 4; i++)
            sum += in[(by * 4 + j) * width + bx * 4 + i];
    float now = sum / 16.f, *before = background + by * columns + bx, change = now - *before;
    *before += follow * change;
    if (__nvvm_fabs_f(change) > threshold)
        __atomic_fetch_add(cells + (by / 4) * cell_columns + bx / 4, 1, __ATOMIC_RELAXED);
}
