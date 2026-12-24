//! What all faces share.

/// The average of the numbers that the model gives for 1116 faces of strangers in the
/// pictures of COCO. Everybody has this in common, so it says nothing about who it is,
/// and it makes strangers look alike. For another model it has to be measured again:
/// see docs/reports/2026-12-24-names-for-faces.md.
#[rustfmt::skip]
const SHARED: [f32; 128] = [
    -0.0597, -0.0114, 0.0569, 0.0026, 0.0574, 0.0355, 0.0097, -0.0145,
    -0.0458, 0.0140, 0.0227, 0.0512, 0.0303, -0.0087, 0.0257, 0.0020,
    -0.0332, -0.0081, -0.0759, -0.0073, -0.0050, -0.0214, 0.0025, -0.0364,
    0.0, 0.0297, 0.0, -0.0092, -0.0195, -0.0002, 0.0189, 0.0276,
    0.0249, 0.0009, 0.0117, -0.0008, -0.0234, 0.0350, 0.0119, 0.0030,
    0.0243, -0.0161, 0.0082, 0.0152, 0.0304, -0.0147, -0.0254, -0.0001,
    -0.0142, 0.0095, -0.0036, 0.0092, 0.0051, 0.0130, -0.0063, 0.0035,
    0.0276, -0.0470, -0.0406, -0.0082, -0.0084, 0.0223, -0.0645, -0.0178,
    0.0228, -0.0229, 0.0331, 0.0230, 0.0080, 0.0209, 0.0117, 0.0007,
    0.0190, -0.0277, 0.0270, -0.0234, -0.0079, -0.0009, -0.0613, -0.0419,
    -0.0152, -0.0048, -0.0263, 0.0242, -0.0374, 0.0255, 0.0150, -0.0293,
    0.0137, 0.0028, 0.0026, 0.0406, 0.0580, 0.0530, -0.0363, -0.0134,
    -0.0028, 0.0333, -0.0175, 0.0273, 0.0191, 0.0088, -0.0112, -0.0508,
    0.0006, -0.0162, -0.0071, 0.0260, 0.0522, -0.0147, 0.0456, -0.0287,
    -0.0261, -0.0312, 0.0320, 0.0357, -0.0269, -0.0001, 0.0040, 0.0076,
    -0.0062, 0.0013, 0.0450, 0.0119, 0.0388, -0.0582, -0.0095, 0.0300,
];

/// The numbers of a face without what it shares with all others, of length 1.
pub fn own_traits(face: &[f32]) -> Vec<f32> {
    if face.len() != SHARED.len() {
        return face.to_vec();
    }
    let mut own: Vec<f32> = face.iter().zip(SHARED).map(|(f, s)| f - s).collect();
    let length = own.iter().map(|v| v * v).sum::<f32>().sqrt();
    if length > 1e-3 {
        own.iter_mut().for_each(|v| *v /= length);
    }
    own
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::likeness;

    /// A face that has nothing of its own but one number.
    fn stranger(place: usize) -> Vec<f32> {
        let mut face = SHARED.to_vec();
        face[place] += 0.4;
        let length = likeness(&face, &face).sqrt();
        face.iter().map(|v| v / length).collect()
    }

    #[test]
    fn what_all_share_makes_nobody_alike() {
        let (a, b) = (stranger(3), stranger(90));
        assert!(likeness(&a, &b) > 0.35, "{}", likeness(&a, &b));
        let (a, b) = (own_traits(&a), own_traits(&b));
        assert!(likeness(&a, &b) < 0.25, "{}", likeness(&a, &b));
        assert!((likeness(&a, &a) - 1.0).abs() < 1e-5);
        // The numbers of another model stay as they are.
        assert_eq!(own_traits(&[0.6, 0.8]), [0.6, 0.8]);
        assert!(own_traits(&SHARED).iter().all(|v| v.abs() < 1e-6));
    }
}
