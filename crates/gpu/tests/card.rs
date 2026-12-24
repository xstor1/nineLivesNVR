//! Tests that need an NVIDIA card: `cargo test -p gpu -- --ignored`.
#![allow(clippy::unwrap_used, reason = "tests")]

use std::sync::Arc;

use gpu::{
    Codec, Colour, Counters, Cuda, Decoder, Image, Kernels, Motion, Normalisation, Pool, Tensor,
};

/// Repeatable noise with some structure, as NV12.
fn picture(width: usize, height: usize, seed: u32) -> Vec<u8> {
    let mut state = seed | 1;
    (0..Image::bytes(width, height))
        .map(|i| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((i % width) as u32 * 160 / width as u32 + (state >> 26) + 16) as u8
        })
        .collect()
}

fn card() -> (Arc<Cuda>, Kernels, Pool) {
    let cuda = Cuda::open(0).unwrap();
    let kernels = Kernels::load(&cuda).unwrap();
    let pool = Pool::new(&cuda, 4);
    (cuda, kernels, pool)
}

/// The checksum FFmpeg writes with `-f framecrc`.
fn adler32(data: &[u8]) -> u32 {
    let (a, b) = data.iter().fold((0u32, 0u32), |(a, b), &byte| {
        let a = (a + u32::from(byte)) % 65521;
        (a, (b + a) % 65521)
    });
    b << 16 | a
}

/// Splits a stream at its access unit delimiters.
fn frames(stream: &[u8], delimiter: fn(u8) -> bool) -> Vec<&[u8]> {
    let starts: Vec<usize> = (0..stream.len() - 4)
        .filter(|&i| stream[i..i + 4] == [0, 0, 0, 1] && delimiter(stream[i + 4]))
        .chain([stream.len()])
        .collect();
    starts.windows(2).map(|w| &stream[w[0]..w[1]]).collect()
}

fn expected(text: &str) -> Vec<u32> {
    text.lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| u32::from_str_radix(l.rsplit("0x").next().unwrap().trim(), 16).unwrap())
        .collect()
}

fn h264() -> Vec<&'static [u8]> {
    frames(include_bytes!("data/h264.bin"), |b| b & 31 == 9)
}
fn h265() -> Vec<&'static [u8]> {
    frames(include_bytes!("data/h265.bin"), |b| b >> 1 & 63 == 35)
}

#[test]
#[ignore = "needs a graphics card"]
fn decodes_exactly_like_ffmpeg_and_without_delay() {
    let (cuda, _, pool) = card();
    for (codec, frames, sums) in [
        (Codec::H264, h264(), include_str!("data/h264.crc")),
        (Codec::H265, h265(), include_str!("data/h265.crc")),
    ] {
        let sums = expected(sums);
        assert_eq!(frames.len(), sums.len());
        let mut decoder = Decoder::new(&cuda, codec, pool.clone(), |_| true).unwrap();
        for (i, (frame, sum)) in frames.iter().zip(sums).enumerate() {
            let pictures = decoder.push(frame, i as i64).unwrap();
            assert_eq!(pictures.len(), 1, "{codec:?} frame {i}");
            let picture = &pictures[0];
            assert_eq!(picture.timestamp, i as i64);
            assert_eq!((picture.image.width, picture.image.height), (320, 180));
            let data = picture.image.download().unwrap();
            assert_eq!(adler32(&data), sum, "{codec:?} frame {i}");
        }
    }
}

/// Rewrites a stream the way many cameras send it: allowed to hold 16 pictures
/// back (level 5.1) and without the promise that it never does.
fn without_promise(frame: &[u8]) -> Vec<u8> {
    let Some(at) = (0..frame.len() - 5)
        .find(|&i| frame[i..i + 3] == [0, 0, 1] && frame[i + 3] & 31 == 7)
        .map(|i| i + 4)
    else {
        return frame.to_vec();
    };
    let end = (at..frame.len() - 3)
        .find(|&i| frame[i..i + 3] == [0, 0, 1] || frame[i..i + 4] == [0, 0, 0, 1])
        .unwrap_or(frame.len());
    let sps = &frame[at..end];
    let mut place = 0;
    let mut bits = |n: usize| {
        place += n;
        (place - n..place).fold(0u32, |v, i| {
            v << 1 | u32::from(sps[i / 8] >> (7 - i % 8) & 1)
        })
    };
    let number = |bits: &mut dyn FnMut(usize) -> u32| {
        let zeros = std::iter::repeat_with(|| bits(1)).take_while(|b| *b == 0);
        let zeros = zeros.count();
        (1 << zeros) - 1 + bits(zeros)
    };
    let profile = bits(8);
    bits(16);
    number(&mut bits);
    if profile == 100 {
        for _ in 0..3 {
            number(&mut bits);
        }
        assert_eq!(bits(2), 0, "no scaling lists");
    }
    number(&mut bits);
    match number(&mut bits) {
        0 => _ = number(&mut bits),
        kind => assert_eq!(kind, 2),
    }
    number(&mut bits);
    bits(1);
    number(&mut bits);
    number(&mut bits);
    assert_eq!(bits(1), 1, "whole pictures only");
    bits(1);
    if bits(1) == 1 {
        for _ in 0..4 {
            number(&mut bits);
        }
    }
    assert_eq!(bits(1), 1, "there is something to leave out");
    // Up to here, then a zero for "nothing more", and the closing one.
    let kept = place - 1;
    let mut new: Vec<u8> = sps[..kept.div_ceil(8)].to_vec();
    new.resize((kept + 2).div_ceil(8), 0);
    for i in kept..new.len() * 8 {
        new[i / 8] &= !(128 >> (i % 8));
    }
    new[(kept + 1) / 8] |= 128 >> ((kept + 1) % 8);
    new[2] = 51;
    [&frame[..at], &new, &frame[end..]].concat()
}

#[test]
#[ignore = "needs a graphics card"]
fn a_camera_that_promises_nothing_causes_no_delay() {
    let (cuda, _, pool) = card();
    let sums = expected(include_str!("data/h264-order.crc"));
    let stream = frames(include_bytes!("data/h264-order.bin"), |b| b & 31 == 9);
    let mut decoder = Decoder::new(&cuda, Codec::H264, pool, |_| true).unwrap();
    for (i, (frame, sum)) in stream.iter().zip(&sums).enumerate() {
        let pictures = decoder.push(&without_promise(frame), i as i64).unwrap();
        assert_eq!(pictures.len(), 1, "frame {i}");
        assert_eq!(pictures[0].timestamp, i as i64);
        assert_eq!(adler32(&pictures[0].image.download().unwrap()), *sum);
    }
    assert_eq!(decoder.counters().decoded, sums.len() as u64);
}

#[test]
#[ignore = "needs a graphics card"]
fn pictures_sent_out_of_order_are_put_in_order() {
    let (cuda, _, pool) = card();
    let sums = expected(include_str!("data/h264-reorder.crc"));
    let stream = frames(include_bytes!("data/h264-reorder.bin"), |b| b & 31 == 9);
    let times: Vec<i64> = include_str!("data/h264-reorder.pts")
        .lines()
        .map(|l| l.parse().unwrap())
        .collect();
    assert_eq!((stream.len(), sums.len()), (times.len(), times.len()));
    let mut decoder = Decoder::new(&cuda, Codec::H264, pool, |_| true).unwrap();
    // Twice, with an interruption between.
    for _ in 0..2 {
        let mut seen = Vec::new();
        for (frame, time) in stream.iter().zip(&times) {
            for picture in decoder.push(frame, *time).unwrap() {
                let sum = adler32(&picture.image.download().unwrap());
                assert_eq!(
                    sum, sums[picture.timestamp as usize],
                    "{}",
                    picture.timestamp
                );
                seen.push(picture.timestamp);
            }
        }
        assert!(seen.is_sorted_by(|a, b| a < b), "{seen:?}");
        // The first ones are lost until it is known, the last ones still wait.
        assert!(seen.len() + 6 >= times.len(), "{seen:?}");
        decoder.interrupted().unwrap();
    }
}

#[test]
#[ignore = "needs a graphics card"]
fn the_last_pictures_need_not_wait_for_more() {
    let (cuda, _, pool) = card();
    let sums = expected(include_str!("data/h264-reorder.crc"));
    let stream = frames(include_bytes!("data/h264-reorder.bin"), |b| b & 31 == 9);
    let times = include_str!("data/h264-reorder.pts").lines();
    let times: Vec<i64> = times.map(|l| l.parse().unwrap()).collect();
    let mut decoder = Decoder::new(&cuda, Codec::H264, pool, |_| true).unwrap();
    for (frame, time) in stream.iter().zip(&times) {
        decoder.push(frame, *time).unwrap();
    }
    let last = decoder.finish().unwrap();
    assert!(!last.is_empty(), "something has waited");
    for picture in &last {
        let sum = adler32(&picture.image.download().unwrap());
        assert_eq!(sum, sums[picture.timestamp as usize]);
    }
    let newest = last.iter().map(|p| p.timestamp).max();
    assert_eq!(newest, times.iter().copied().max());
}

#[test]
#[ignore = "needs a graphics card"]
fn copies_only_wanted_pictures_and_counts_the_rest() {
    let cuda = Cuda::open(0).unwrap();
    let pool = Pool::new(&cuda, 2);
    let mut decoder = Decoder::new(&cuda, Codec::H264, pool, |t| t % 3 == 0).unwrap();
    let mut kept = Vec::new();
    let frames = h264();
    for (i, frame) in frames.iter().enumerate() {
        kept.extend(decoder.push(frame, i as i64).unwrap());
    }
    // Only two pictures may exist and both are still held.
    let times: Vec<_> = kept.iter().map(|p| p.timestamp).collect();
    assert_eq!(times, [0, 3]);
    let wanted = frames.len().div_ceil(3) as u64;
    let counters = decoder.counters();
    assert_eq!(counters.decoded, frames.len() as u64);
    assert_eq!(counters.dropped, wanted - 2);
}

#[test]
#[ignore = "needs a graphics card"]
fn survives_damaged_data() {
    let (cuda, _, pool) = card();
    let mut decoder = Decoder::new(&cuda, Codec::H264, pool, |_| true).unwrap();
    let frames = h264();
    for (i, frame) in frames.iter().enumerate() {
        let mut frame = frame.to_vec();
        if i % 4 == 2 {
            let half = frame.len() / 2;
            frame.truncate(half);
        }
        if i % 4 == 3 {
            frame
                .iter_mut()
                .skip(40)
                .step_by(7)
                .for_each(|b| *b ^= 0x5a);
        }
        // An error is allowed, a crash is not.
        let _ = decoder.push(&frame, i as i64);
    }
    decoder.interrupted().unwrap();
    let last = decoder.push(frames[0], 100).unwrap();
    assert!(last.iter().any(|p| p.timestamp == 100), "did not recover");
    assert_ne!(decoder.counters(), Counters::default());
}

/// The same calculation as `to_tensor` in kernels.cu, written independently.
fn to_tensor(data: &[u8], width: usize, height: usize, size: usize, colour: Colour) -> Vec<f32> {
    let plane =
        |offset: usize, step: usize, w: usize, h: usize, x: f64, y: f64, rx: f64, ry: f64| {
            let axis = |centre: f64, reach: f64, length: usize| {
                let first = (centre - reach).floor() as i64 + 1;
                let last = (centre + reach).ceil() as i64 - 1;
                let weights: Vec<(usize, f64)> = (first..=last)
                    .map(|i| {
                        let weight = (1.0 - (i as f64 - centre).abs() / reach).max(0.0);
                        (i.clamp(0, length as i64 - 1) as usize, weight)
                    })
                    .collect();
                let sum: f64 = weights.iter().map(|w| w.1).sum();
                weights
                    .into_iter()
                    .map(move |(i, w)| (i, w / sum))
                    .collect::<Vec<_>>()
            };
            let (xs, ys) = (axis(x, rx, w), axis(y, ry, h));
            let mut sum = 0.0;
            for &(j, wy) in &ys {
                for &(i, wx) in &xs {
                    sum += wx * wy * f64::from(data[offset + j * width + i * step]);
                }
            }
            sum
        };
    let (sx, sy) = (width as f64 / size as f64, height as f64 / size as f64);
    let mut out = vec![0.0; 3 * size * size];
    for py in 0..size {
        for px in 0..size {
            let (x, y) = ((px as f64 + 0.5) * sx, (py as f64 + 0.5) * sy);
            let (rx, ry) = (sx.max(1.0), sy.max(1.0));
            let luma = plane(0, 1, width, height, x - 0.5, y - 0.5, rx, ry);
            let chroma = |shift| {
                let (rx, ry) = ((rx / 2.0).max(1.0), (ry / 2.0).max(1.0));
                let start = width * height + shift;
                plane(
                    start,
                    2,
                    width / 2,
                    height / 2,
                    x / 2.0 - 0.5,
                    y / 2.0 - 0.5,
                    rx,
                    ry,
                ) - 128.0
            };
            let (l, cs) = if colour.full_range {
                (luma / 255.0, 255.0)
            } else {
                ((luma - 16.0) / 219.0, 224.0)
            };
            let (cb, cr) = (chroma(0) / cs, chroma(1) / cs);
            let (kr, kb) = (f64::from(colour.red), f64::from(colour.blue));
            let r = l + 2.0 * (1.0 - kr) * cr;
            let b = l + 2.0 * (1.0 - kb) * cb;
            let g = (l - kr * r - kb * b) / (1.0 - kr - kb);
            for (channel, value) in [r, g, b].into_iter().enumerate() {
                out[(channel * size + py) * size + px] = value.clamp(0.0, 1.0) as f32;
            }
        }
    }
    out
}

#[test]
#[ignore = "needs a graphics card"]
fn prepares_pictures_like_the_reference() {
    let (cuda, kernels, pool) = card();
    let full = Colour {
        full_range: true,
        ..Colour::BT601
    };
    // Smaller, larger and the same as the tensor, with different proportions.
    for (width, height, colour) in [
        (640, 480, Colour::BT601),
        (64, 48, Colour::BT709),
        (128, 128, full),
    ] {
        let data = picture(width, height, 7);
        let image = Image::upload(&pool, width, height, colour, &data).unwrap();
        let mut tensor = Tensor::new(&cuda, 2, 128).unwrap();
        kernels
            .to_tensor(&image, &mut tensor, 1, Normalisation::NONE)
            .unwrap();
        let got = tensor.download().unwrap();
        let (untouched, got) = got.split_at(3 * 128 * 128);
        assert!(untouched.iter().all(|v| *v == 0.0));
        let want = to_tensor(&data, width, height, 128, colour);
        let worst = got
            .iter()
            .zip(&want)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(worst < 0.0005, "{width}x{height}: {worst}");

        kernels
            .to_tensor(&image, &mut tensor, 0, Normalisation::IMAGENET)
            .unwrap();
        let got = tensor.download().unwrap()[0];
        assert!((got - (want[0] - 0.485) / 0.229).abs() < 0.003);
    }
}

#[test]
#[ignore = "needs a graphics card"]
fn measures_motion_where_it_is() {
    let (cuda, kernels, pool) = card();
    let (width, height) = (640, 360);
    let upload = |data: &[u8]| Image::upload(&pool, width, height, Colour::BT601, data).unwrap();
    let still = vec![100; Image::bytes(width, height)];
    let mut moved = still.clone();
    // One whole cell and a quarter of the one next to it, in the last row,
    // which has only 8 of 16 lines.
    for y in 352..360 {
        moved[y * width + 32..y * width + 52].fill(150);
    }
    let mut motion = Motion::new(&cuda, width, height).unwrap();
    let mut update = |data: &[u8]| motion.update(&kernels, &upload(data), 0.5, 20.0).unwrap();
    assert!(
        update(&moved).iter().all(|c| *c == 0),
        "the first picture is the background"
    );
    assert!(update(&moved).iter().all(|c| *c == 0));
    let cells = update(&still);
    let (columns, rows) = Motion::grid(width, height);
    assert_eq!((columns, rows, cells.len()), (40, 23, 920));
    let changed: Vec<_> = cells.iter().enumerate().filter(|c| *c.1 > 0).collect();
    assert_eq!(changed, [(22 * 40 + 2, &8), (22 * 40 + 3, &2)]);
    // The background follows: 150 → 125 → 112.5, which is within the threshold.
    assert_eq!(update(&still)[22 * 40 + 2], 8);
    assert_eq!(update(&still)[22 * 40 + 2], 0);
}

/// MiB in use on the whole card. Other programs may take some for a moment.
fn memory() -> i64 {
    let look = |_| {
        std::thread::sleep(std::time::Duration::from_millis(150));
        let table = std::process::Command::new("nvidia-smi")
            .args(["--query-gpu=memory.used", "--format=csv,noheader,nounits"])
            .output();
        let table = String::from_utf8(table.unwrap().stdout).unwrap();
        table.trim().parse::<i64>().unwrap()
    };
    (0..12).map(look).min().unwrap()
}

/// Needs `NVR_MODEL`, `NVR_RUNTIME` and `NVR_SIZE`, the width of its pictures. One
/// test at a time, because it looks at the whole card.
#[test]
#[ignore = "needs a graphics card, a model and ONNX Runtime"]
fn a_model_does_not_take_its_memory_twice() {
    let variable = |name: &str| std::env::var_os(name).map(std::path::PathBuf::from);
    let (Some(file), Some(library)) = (variable("NVR_MODEL"), variable("NVR_RUNTIME")) else {
        return eprintln!("NVR_MODEL or NVR_RUNTIME is not set");
    };
    let size = std::env::var("NVR_SIZE").map_or(640, |s| s.parse().unwrap());
    let (cuda, _, _) = card();
    let runtime = gpu::Runtime::load(&library).unwrap();
    let mut model = gpu::Model::load(&runtime, &cuda, &file).unwrap();
    let mut tensor = Tensor::new(&cuda, 4, size).unwrap();
    model.run(&mut tensor).unwrap();
    let first = memory();
    for _ in 0..3 {
        model.run(&mut tensor).unwrap();
    }
    let more = memory() - first;
    eprintln!("{more} MiB more after the first run");
    assert!(more < 40, "{more} MiB more after the first run");
}

/// Speed and memory of a model: `NVR_MODEL=… NVR_RUNTIME=… cargo test -p gpu
/// --release --test card speed -- --ignored --nocapture`.
#[test]
#[ignore = "needs a graphics card, a model and ONNX Runtime"]
fn speed_of_a_model() {
    let variable = |name: &str| std::env::var_os(name).map(std::path::PathBuf::from);
    let (Some(file), Some(library)) = (variable("NVR_MODEL"), variable("NVR_RUNTIME")) else {
        return eprintln!("NVR_MODEL or NVR_RUNTIME is not set");
    };
    let (cuda, _, _) = card();
    let runtime = gpu::Runtime::load(&library).unwrap();
    for count in [1, 2, 4, 8] {
        let mut model = gpu::Model::load(&runtime, &cuda, &file).unwrap();
        let mut tensor = Tensor::new(&cuda, count, 640).unwrap();
        for _ in 0..5 {
            model.run(&mut tensor).unwrap();
        }
        let started = std::time::Instant::now();
        let runs = 200 / count;
        for _ in 0..runs {
            model.run(&mut tensor).unwrap();
        }
        let ms = started.elapsed().as_secs_f64() * 1000.0 / runs as f64;
        eprintln!(
            "{count} pictures: {ms:.1} ms, {:.0}/s",
            count as f64 * 1000.0 / ms
        );
    }
    let table = std::process::Command::new("nvidia-smi")
        .args(["--query-gpu=memory.used", "--format=csv,noheader"])
        .output();
    eprintln!(
        "whole card: {}",
        String::from_utf8_lossy(&table.unwrap().stdout)
    );
}
