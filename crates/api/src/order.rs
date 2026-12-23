//! Tells the browser that the live video has its pictures in order.
//!
//! Many cameras send H.264 without saying that they never reorder pictures. A
//! decoder must then wait for up to 16 more before it shows one: live video is
//! seconds late, and a key frame alone is never shown. So the promise is added
//! to the description of the stream (SPS). go2rtc hands frames out in the order
//! they came, so there is nothing to put in order.

use axum::body::Bytes;

use crate::still::{boxes, is_key};

/// Reads the bits of an SPS. Zero after the end; `at` tells whether it got there.
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn read(&mut self, count: usize) -> u32 {
        (0..count).fold(0, |value, _| {
            let byte = self.data.get(self.at / 8).copied().unwrap_or(0);
            let bit = byte >> (7 - self.at % 8) & 1;
            self.at += 1;
            value << 1 | u32::from(bit)
        })
    }
    fn flag(&mut self) -> bool {
        self.read(1) == 1
    }
    /// Exp-Golomb code. `None` if it is longer than any in an SPS.
    fn number(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while !self.flag() {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some(((1u64 << zeros) - 1) as u32 + self.read(zeros))
    }
    /// The same for a number with a sign.
    fn signed(&mut self) -> Option<i64> {
        let code = i64::from(self.number()?);
        Some(if code % 2 == 0 {
            -code / 2
        } else {
            code / 2 + 1
        })
    }
}

#[derive(Default)]
struct Writer {
    data: Vec<u8>,
    bits: usize,
}

impl Writer {
    fn write(&mut self, value: u32, count: usize) {
        for i in (0..count).rev() {
            if self.bits.is_multiple_of(8) {
                self.data.push(0);
            }
            if let Some(last) = self.data.last_mut() {
                *last |= ((value >> i & 1) as u8) << (7 - self.bits % 8);
            }
            self.bits += 1;
        }
    }
    fn number(&mut self, value: u32) {
        let length = (value + 1).ilog2() as usize;
        self.write(0, length);
        self.write(value + 1, length + 1);
    }
}

fn skip_scaling_list(bits: &mut Bits, size: usize) -> Option<()> {
    let (mut last, mut next) = (8, 8);
    for _ in 0..size {
        if next != 0 {
            next = (last + bits.signed()?).rem_euclid(256);
        }
        if next != 0 {
            last = next;
        }
    }
    Some(())
}

fn skip_buffering(bits: &mut Bits) -> Option<()> {
    let count = bits.number()?;
    bits.read(8);
    for _ in 0..=count.min(31) {
        bits.number()?;
        bits.number()?;
        bits.read(1);
    }
    bits.read(20);
    Some(())
}

/// Reads up to where the promise belongs. Returns the number of pictures kept
/// for reference and whether there are any optional parameters (VUI) before it.
/// `None` if there is a promise already, or something unknown.
fn find_place(bits: &mut Bits) -> Option<(u32, bool)> {
    let profile = bits.read(8);
    bits.read(16);
    bits.number()?;
    if matches!(
        profile,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        let chroma = bits.number()?;
        if chroma == 3 {
            bits.read(1);
        }
        bits.number()?;
        bits.number()?;
        bits.read(1);
        if bits.flag() {
            for i in 0..if chroma == 3 { 12 } else { 8 } {
                if bits.flag() {
                    skip_scaling_list(bits, if i < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    bits.number()?;
    match bits.number()? {
        0 => {
            bits.number()?;
        }
        1 => {
            bits.read(1);
            bits.number()?;
            bits.number()?;
            for _ in 0..bits.number()?.min(255) {
                bits.number()?;
            }
        }
        _ => {}
    }
    let references = bits.number()?;
    bits.read(1);
    bits.number()?;
    bits.number()?;
    if !bits.flag() {
        bits.read(1);
    }
    bits.read(1);
    if bits.flag() {
        for _ in 0..4 {
            bits.number()?;
        }
    }
    if !bits.flag() {
        return Some((references, false));
    }
    if bits.flag() && bits.read(8) == 255 {
        bits.read(32);
    }
    if bits.flag() {
        bits.read(1);
    }
    if bits.flag() {
        bits.read(4);
        if bits.flag() {
            bits.read(24);
        }
    }
    if bits.flag() {
        bits.number()?;
        bits.number()?;
    }
    if bits.flag() {
        bits.read(65);
    }
    let mut buffering = false;
    for _ in 0..2 {
        if bits.flag() {
            buffering = true;
            skip_buffering(bits)?;
        }
    }
    if buffering {
        bits.read(1);
    }
    bits.read(1);
    (!bits.flag()).then_some((references, true))
}

/// An SPS (with its first byte) that promises pictures in order. `None` if it
/// says something about it already.
fn promise(sps: &[u8]) -> Option<Vec<u8>> {
    let (kind, body) = sps.split_first()?;
    if kind & 31 != 7 {
        return None;
    }
    // A 3 after two zeros only prevents a false start code.
    let mut data = Vec::with_capacity(body.len());
    for &byte in body {
        if !(byte == 3 && data.ends_with(&[0, 0])) {
            data.push(byte);
        }
    }
    let mut bits = Bits { data: &data, at: 0 };
    let (references, optional) = find_place(&mut bits)?;
    // At least the closing bit follows.
    if bits.at >= data.len() * 8 {
        return None;
    }
    let kept = bits.at - 1;
    let mut new = Writer::default();
    let mut bits = Bits { data: &data, at: 0 };
    for _ in 0..kept {
        new.write(bits.read(1), 1);
    }
    if !optional {
        // There are optional parameters now, but none of the first eight.
        new.write(1, 1);
        new.write(0, 8);
    }
    // The first five say what holds without them, too.
    new.write(0b11, 2);
    for value in [2, 1, 16, 16, 0, references] {
        new.number(value);
    }
    new.write(1, 1);
    let mut out = vec![*kind];
    let mut zeros = 0;
    for byte in new.data {
        if zeros >= 2 && byte <= 3 {
            out.push(3);
            zeros = 0;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        out.push(byte);
    }
    Some(out)
}

fn make_box(name: &[u8], content: &[u8]) -> Option<Vec<u8>> {
    let size = u32::try_from(content.len() + 8).ok()?;
    Some([&size.to_be_bytes()[..], name, content].concat())
}

/// The decoder configuration (`avcC`) with a new SPS, and the old one.
fn change_configuration(content: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let (head, rest) = content.split_at_checked(6)?;
    // One SPS, as from every camera.
    if head[5] & 31 != 1 {
        return None;
    }
    let (length, rest) = rest.split_at_checked(2)?;
    let length = usize::from(u16::from_be_bytes([length[0], length[1]]));
    let (old, rest) = rest.split_at_checked(length)?;
    let new = promise(old)?;
    let length = u16::try_from(new.len()).ok()?.to_be_bytes();
    Some(([head, &length, &new, rest].concat(), old.to_vec()))
}

/// Finds the configuration in nested boxes and rebuilds all those around it.
fn change_boxes(data: &[u8], old: &mut Option<Vec<u8>>) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() + 16);
    let mut read = 0;
    for (name, content) in boxes(data) {
        read += content.len() + 8;
        // What comes before the boxes inside.
        let before = match name {
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" => Some(0),
            b"stsd" => Some(8),
            b"avc1" | b"avc3" => Some(78),
            _ => None,
        };
        let content = if name == b"avcC" {
            let (new, sps) = change_configuration(content)?;
            *old = Some(sps);
            new
        } else if let Some(before) = before {
            let (head, inside) = content.split_at_checked(before)?;
            [head, &change_boxes(inside, old)?].concat()
        } else {
            content.to_vec()
        };
        out.extend(make_box(name, &content)?);
    }
    (read == data.len()).then_some(out)
}

/// Changes the pieces of one live video on their way to the browser.
#[derive(Default)]
pub struct Order {
    /// The SPS that was replaced. go2rtc repeats it in every key frame.
    old: Option<Vec<u8>>,
}

impl Order {
    /// The same for a whole file with a single picture.
    pub fn picture(file: Vec<u8>) -> Vec<u8> {
        let media = boxes(&file)
            .take_while(|(name, _)| name != b"moof")
            .map(|(_, content)| content.len() + 8)
            .sum::<usize>();
        let mut frame = Bytes::from(file);
        let header = frame.split_to(media);
        let mut order = Self::default();
        [order.pass(header), order.pass(frame)].concat()
    }

    /// Whatever is not understood passes as it is.
    pub fn pass(&mut self, piece: Bytes) -> Bytes {
        if boxes(&piece).any(|(name, _)| name == b"moov") {
            let mut old = None;
            let changed = change_boxes(&piece, &mut old);
            self.old = old;
            return match changed {
                Some(changed) if self.old.is_some() => changed.into(),
                _ => {
                    self.old = None;
                    piece
                }
            };
        }
        match &self.old {
            Some(old) if is_key(&piece) => blank(&piece, old).map_or(piece, Bytes::from),
            _ => piece,
        }
    }
}

/// Overwrites the old SPS in a frame by a message without meaning (SEI) of the
/// same length, because all lengths and places around it have to stay.
fn blank(piece: &[u8], old: &[u8]) -> Option<Vec<u8>> {
    let size = u8::try_from(old.len().checked_sub(4)?).ok()?;
    if size == 255 {
        return None;
    }
    let mut out = piece.to_vec();
    let mut place = 0;
    let mut found = false;
    for (name, content) in boxes(piece) {
        let mut at = place + 8;
        place = at + content.len();
        if name != b"mdat" {
            continue;
        }
        while let Some(length) = piece.get(at..at + 4).filter(|_| at + 4 <= place) {
            let length = u32::from_be_bytes([length[0], length[1], length[2], length[3]]);
            let end = (at + 4).checked_add(usize::try_from(length).ok()?)?;
            let part = out.get_mut(at + 4..end)?;
            if part == old {
                found = true;
                part.fill(0xff);
                // Kind 6 with a message of kind 3, which only fills space.
                part[..3].copy_from_slice(&[6, 3, size]);
                *part.last_mut()? = 0x80;
            }
            at = end;
        }
    }
    found.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As many cameras send it: main profile, level 5.1, 640x480, one reference
    /// picture, with a frame rate but without a promise.
    fn camera(optional: bool) -> Vec<u8> {
        let mut w = Writer::default();
        w.write(0x4d_0033, 24);
        for value in [0, 4, 0, 4, 1] {
            w.number(value);
        }
        w.write(0, 1);
        w.number(39);
        w.number(29);
        // Whole pictures, direct inference, no cropping.
        w.write(0b110, 3);
        w.write(u32::from(optional), 1);
        if optional {
            // Only timing: 1 tick of 25, fixed.
            w.write(0b0_0001, 5);
            w.write(1, 32);
            w.write(25, 32);
            w.write(1, 1);
            // No buffering twice, no picture structure, no promise.
            w.write(0, 4);
        }
        w.write(1, 1);
        let mut out = vec![0x67];
        for byte in w.data {
            if out.ends_with(&[0, 0]) && byte <= 3 {
                out.push(3);
            }
            out.push(byte);
        }
        out
    }

    fn plain(sps: &[u8]) -> Vec<u8> {
        let mut data = Vec::new();
        for &byte in &sps[1..] {
            if !(byte == 3 && data.ends_with(&[0, 0])) {
                data.push(byte);
            }
        }
        data
    }

    #[test]
    fn a_promise_is_added_once() {
        for optional in [false, true] {
            let old = camera(optional);
            let new = promise(&old).unwrap();
            assert_eq!(new[..4], old[..4]);
            assert!(!new.windows(3).any(|w| w[..2] == [0, 0] && w[2] < 3));
            assert_eq!(promise(&new), None, "there is one already");
            let data = plain(&new);
            let mut bits = Bits { data: &data, at: 0 };
            assert_eq!(find_place(&mut bits), None);
            assert!(bits.flag());
            let values: Vec<_> = (0..6).map(|_| bits.number().unwrap()).collect();
            // Nothing is reordered and one picture is kept.
            assert_eq!(values, [2, 1, 16, 16, 0, 1]);
            assert!(bits.flag(), "closing bit");
        }
    }

    #[test]
    fn nonsense_is_left_alone() {
        assert_eq!(promise(&[]), None);
        assert_eq!(promise(&[0x68, 1, 2, 3]), None);
        let good = camera(true);
        for length in 1..good.len() - 1 {
            let _ = promise(&good[..length]);
        }
        for i in 0..good.len() * 8 {
            let mut bad = good.clone();
            bad[i / 8] ^= 128 >> (i % 8);
            let _ = promise(&bad);
        }
        assert_eq!(promise(&[0x67; 4]), None);
        assert_eq!(promise(&[&[0x67][..], &[0; 200]].concat()), None);
    }

    fn header(sps: &[u8]) -> Vec<u8> {
        let length = (sps.len() as u16).to_be_bytes();
        let avcc = [
            &[1, 0x4d, 0, 0x33, 0xff, 0xe1][..],
            &length,
            sps,
            &[1, 0, 2, 0x68, 9],
        ];
        let avcc = make_box(b"avcC", &avcc.concat()).unwrap();
        let mut inside = make_box(b"avc1", &[&[7; 78][..], &avcc].concat()).unwrap();
        inside = make_box(b"stsd", &[&[0; 8][..], &inside].concat()).unwrap();
        for name in [b"stbl", b"minf", b"mdia", b"trak", b"moov"] {
            let other = make_box(b"free", &[5; 9]).unwrap();
            inside = make_box(name, &[inside, other].concat()).unwrap();
        }
        [make_box(b"ftyp", b"iso5").unwrap(), inside].concat()
    }

    fn frame(sps: &[u8]) -> Vec<u8> {
        let mut data = Vec::new();
        for part in [sps, &[0x68, 9], &[0x65, 1, 2, 3]] {
            data.extend((part.len() as u32).to_be_bytes());
            data.extend(part);
        }
        // Without flags it counts as a key frame.
        let moof = make_box(b"moof", &make_box(b"traf", &[]).unwrap()).unwrap();
        [moof, make_box(b"mdat", &data).unwrap()].concat()
    }

    #[test]
    fn the_description_is_changed_everywhere() {
        let old = camera(true);
        let new = promise(&old).unwrap();
        let mut order = Order::default();
        assert_eq!(order.pass(header(&old).into()), header(&new));
        let passed = order.pass(frame(&old).into());
        let whole = frame(&old);
        assert_eq!(passed.len(), whole.len());
        let at = whole.windows(old.len()).position(|w| w == old).unwrap();
        assert_eq!(passed[at..at + 3], [6, 3, old.len() as u8 - 4]);
        assert_eq!(passed[at + old.len() - 1], 0x80);
        assert_eq!(passed[..at], whole[..at]);
        assert_eq!(passed[at + old.len()..], whole[at + old.len()..]);
        assert_eq!(
            Order::picture([header(&old), frame(&old)].concat()),
            [header(&new), passed.to_vec()].concat()
        );
        // Another one means that the camera was changed.
        let other = frame(&camera(false));
        assert_eq!(order.pass(other.clone().into()), other);
    }

    #[test]
    fn a_stream_that_promises_passes_untouched() {
        let good = promise(&camera(true)).unwrap();
        let mut order = Order::default();
        assert_eq!(order.pass(header(&good).into()), header(&good));
        assert_eq!(order.pass(frame(&good).into()), frame(&good));
        for cut in [3, 60, 200] {
            let part = header(&camera(true))[..cut].to_vec();
            assert_eq!(order.pass(part.clone().into()), part);
        }
    }
}
