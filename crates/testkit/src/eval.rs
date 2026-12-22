//! Compares detections with human annotations, both in COCO format.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct GroundTruth {
    info: Info,
    images: Vec<Image>,
    annotations: Vec<Annotation>,
    categories: Vec<Category>,
}

/// Required on purpose: model output must never pass for human annotations.
#[derive(Debug, Deserialize)]
struct Info {
    annotation_source: String,
    approved_by: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Image {
    id: u64,
}

#[derive(Debug, Deserialize)]
struct Annotation {
    image_id: u64,
    category_id: u64,
    bbox: [f64; 4],
    #[serde(default)]
    iscrowd: u8,
}

#[derive(Debug, Deserialize)]
struct Category {
    id: u64,
    name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Detection {
    image_id: u64,
    category_id: u64,
    bbox: [f64; 4],
    score: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClassResult {
    pub name: String,
    pub objects: usize,
    pub ap50: f64,
    pub ap50_95: f64,
    pub precision: f64,
    pub recall: f64,
}

fn iou(a: &[f64; 4], b: &[f64; 4]) -> f64 {
    let w = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
    let h = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    let inter = w.max(0.0) * h.max(0.0);
    let union = a[2] * a[3] + b[2] * b[3] - inter;
    if union > 0.0 { inter / union } else { 0.0 }
}

/// For detections ordered by falling score: hit, miss, or `None` when the
/// detection only matches a region marked as a crowd and does not count.
fn matches(truth: &[&Annotation], detections: &[&Detection], threshold: f64) -> Vec<Option<bool>> {
    let mut by_image: HashMap<u64, Vec<(&Annotation, bool)>> = HashMap::new();
    for a in truth {
        by_image.entry(a.image_id).or_default().push((a, false));
    }
    detections
        .iter()
        .map(|d| {
            let Some(objects) = by_image.get_mut(&d.image_id) else {
                return Some(false);
            };
            let best = objects
                .iter_mut()
                .filter(|(a, used)| a.iscrowd == 0 && !used)
                .map(|o| (iou(&o.0.bbox, &d.bbox), o))
                .filter(|(overlap, _)| *overlap >= threshold)
                .max_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((_, object)) = best {
                object.1 = true;
                return Some(true);
            }
            let crowd = objects
                .iter()
                .any(|(a, _)| a.iscrowd != 0 && iou(&a.bbox, &d.bbox) >= threshold);
            if crowd { None } else { Some(false) }
        })
        .collect()
}

/// COCO average precision: precision sampled at 101 recall levels.
fn average_precision(hits: &[Option<bool>], objects: usize) -> f64 {
    let (mut tp, mut fp) = (0.0, 0.0);
    let mut curve: Vec<(f64, f64)> = Vec::new();
    for hit in hits.iter().flatten() {
        if *hit {
            tp += 1.0
        } else {
            fp += 1.0
        }
        curve.push((tp / objects as f64, tp / (tp + fp)));
    }
    for i in (1..curve.len()).rev() {
        curve[i - 1].1 = curve[i - 1].1.max(curve[i].1);
    }
    let at = |recall: f64| {
        curve
            .iter()
            .find(|c| c.0 >= recall - 1e-9)
            .map_or(0.0, |c| c.1)
    };
    (0..=100).map(|i| at(f64::from(i) / 100.0)).sum::<f64>() / 101.0
}

pub fn evaluate(
    truth: &GroundTruth,
    detections: &[Detection],
    min_score: f64,
) -> Result<Vec<ClassResult>> {
    let known = |id: u64| truth.images.iter().any(|i| i.id == id);
    ensure!(
        truth.annotations.iter().all(|a| known(a.image_id)),
        "annotation of an unknown image"
    );
    ensure!(
        detections.iter().all(|d| known(d.image_id)),
        "detection in an unknown image"
    );
    let names: BTreeMap<u64, &str> = truth
        .categories
        .iter()
        .map(|c| (c.id, c.name.as_str()))
        .collect();
    let mut results = Vec::new();
    for (id, name) in names {
        let objects: Vec<_> = truth
            .annotations
            .iter()
            .filter(|a| a.category_id == id)
            .collect();
        let count = objects.iter().filter(|a| a.iscrowd == 0).count();
        if count == 0 {
            continue;
        }
        let mut found: Vec<_> = detections.iter().filter(|d| d.category_id == id).collect();
        found.sort_by(|a, b| b.score.total_cmp(&a.score));
        let ap = |threshold| average_precision(&matches(&objects, &found, threshold), count);
        let ap50_95 = (0..10).map(|i| ap(0.5 + 0.05 * f64::from(i))).sum::<f64>() / 10.0;
        let confident: Vec<_> = found
            .iter()
            .copied()
            .filter(|d| d.score >= min_score)
            .collect();
        let hits = matches(&objects, &confident, 0.5);
        let tp = hits.iter().filter(|h| **h == Some(true)).count() as f64;
        let counted = hits.iter().flatten().count() as f64;
        results.push(ClassResult {
            name: name.to_owned(),
            objects: count,
            ap50: ap(0.5),
            ap50_95,
            precision: if counted > 0.0 { tp / counted } else { 0.0 },
            recall: tp / count as f64,
        });
    }
    Ok(results)
}

pub fn run(truth: &Path, detections: &Path, min_score: f64) -> Result<String> {
    let read = |p: &Path| {
        std::fs::read_to_string(p).with_context(|| format!("cannot read {}", p.display()))
    };
    let truth: GroundTruth = serde_json::from_str(&read(truth)?).context(
        "annotations are not valid COCO with info.annotation_source and info.approved_by",
    )?;
    ensure!(
        truth.info.annotation_source == "human",
        "annotation_source is {:?}; only \"human\" annotations can be used as ground truth",
        truth.info.annotation_source
    );
    let detections: Vec<Detection> = serde_json::from_str(&read(detections)?)
        .context("detections are not a COCO result list")?;
    let results = evaluate(&truth, &detections, min_score)?;
    ensure!(!results.is_empty(), "the annotations contain no objects");

    let mut text = String::new();
    match &truth.info.approved_by {
        Some(name) => writeln!(text, "Annotations approved by: {name}")?,
        None => writeln!(
            text,
            "WARNING: annotations are not approved, results are preliminary"
        )?,
    }
    writeln!(
        text,
        "Images: {}, score threshold: {min_score}\n",
        truth.images.len()
    )?;
    writeln!(
        text,
        "| class | objects | AP50 | AP50-95 | precision | recall |"
    )?;
    writeln!(text, "|---|---|---|---|---|---|")?;
    for r in results {
        let ClassResult {
            name,
            objects,
            ap50,
            ap50_95,
            precision,
            recall,
        } = r;
        writeln!(
            text,
            "| {name} | {objects} | {ap50:.3} | {ap50_95:.3} | {precision:.3} | {recall:.3} |"
        )?;
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn truth(objects: &[(u64, [f64; 4], u8)]) -> GroundTruth {
        GroundTruth {
            info: Info {
                annotation_source: "human".into(),
                approved_by: None,
            },
            images: vec![Image { id: 1 }, Image { id: 2 }],
            annotations: objects
                .iter()
                .map(|&(image_id, bbox, iscrowd)| Annotation {
                    image_id,
                    category_id: 1,
                    bbox,
                    iscrowd,
                })
                .collect(),
            categories: vec![Category {
                id: 1,
                name: "person".into(),
            }],
        }
    }

    fn det(image_id: u64, bbox: [f64; 4], score: f64) -> Detection {
        Detection {
            image_id,
            category_id: 1,
            bbox,
            score,
        }
    }

    const A: [f64; 4] = [0.0, 0.0, 10.0, 10.0];
    const B: [f64; 4] = [50.0, 50.0, 10.0, 10.0];

    #[test]
    fn perfect_detections_score_one() {
        let r = evaluate(
            &truth(&[(1, A, 0), (2, B, 0)]),
            &[det(1, A, 0.9), det(2, B, 0.8)],
            0.5,
        );
        let r = &r.unwrap()[0];
        assert!((r.ap50 - 1.0).abs() < 1e-9 && (r.ap50_95 - 1.0).abs() < 1e-9);
        assert_eq!((r.precision, r.recall, r.objects), (1.0, 1.0, 2));
    }

    #[test]
    fn known_precision_recall_curve() {
        // hit, miss, hit with two objects: precision 1 up to recall 0.5, then 2/3.
        let d = [
            det(1, A, 0.9),
            det(1, [80.0, 0.0, 5.0, 5.0], 0.8),
            det(2, B, 0.7),
        ];
        let r = &evaluate(&truth(&[(1, A, 0), (2, B, 0)]), &d, 0.5).unwrap()[0];
        let expected = (51.0 + 50.0 * 2.0 / 3.0) / 101.0;
        assert!((r.ap50 - expected).abs() < 1e-9, "{}", r.ap50);
        assert!((r.precision - 2.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn second_detection_of_the_same_object_is_wrong() {
        let r = &evaluate(&truth(&[(1, A, 0)]), &[det(1, A, 0.9), det(1, A, 0.8)], 0.5).unwrap()[0];
        assert_eq!((r.precision, r.recall), (0.5, 1.0));
    }

    #[test]
    fn overlap_decides_and_images_are_separate() {
        // Intersection 50, union 150.
        assert!((iou(&A, &[5.0, 0.0, 10.0, 10.0]) - 1.0 / 3.0).abs() < 1e-9);
        let r = &evaluate(&truth(&[(1, A, 0)]), &[det(2, A, 0.9)], 0.5).unwrap()[0];
        assert_eq!(r.recall, 0.0);
    }

    #[test]
    fn crowds_are_neither_objects_nor_errors() {
        let t = truth(&[(1, A, 0), (1, B, 1)]);
        let r = &evaluate(&t, &[det(1, A, 0.9), det(1, B, 0.8)], 0.5).unwrap()[0];
        assert_eq!((r.objects, r.precision), (1, 1.0));
    }

    #[test]
    fn unknown_image_is_an_error() {
        assert!(evaluate(&truth(&[(1, A, 0)]), &[det(7, A, 0.9)], 0.5).is_err());
    }

    #[test]
    fn annotations_must_state_their_origin() {
        let text = r#"{"info":{},"images":[],"annotations":[],"categories":[]}"#;
        assert!(serde_json::from_str::<GroundTruth>(text).is_err());
    }
}
