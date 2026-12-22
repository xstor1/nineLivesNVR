//! Configuration and statistics of the Frigate instance used for comparison.

use serde_json::{Map, Value, json};

use crate::config::{Camera, Clips, Codec};

/// Mirrors a real installation: recording from the main stream, detection from
/// the substream on the GPU. Search and recognition features stay off, because
/// the system it is compared with does not have them yet.
pub fn config(cameras: &[Camera], clips: &Clips) -> anyhow::Result<String> {
    let mut streams = Map::new();
    let mut list = Map::new();
    for c in cameras {
        let sub = clips.encoding(&c.sub)?;
        let preset = match sub.codec {
            Codec::H264 => "preset-nvidia-h264",
            Codec::H265 => "preset-nvidia-h265",
        };
        for (suffix, stream) in [("", "main"), ("_sub", "sub")] {
            let url = format!("rtsp://{}:8554/{stream}", c.name);
            streams.insert(format!("{}{suffix}", c.name), json!([url]));
        }
        let input = |suffix: &str, role: &str| {
            let path = format!("rtsp://127.0.0.1:8554/{}{suffix}?video=copy", c.name);
            json!({"path": path, "roles": [role]})
        };
        list.insert(
            c.name.clone(),
            json!({
                "ffmpeg": {
                    "hwaccel_args": preset,
                    "inputs": [input("", "record"), input("_sub", "detect")],
                },
                "detect": {"width": sub.width, "height": sub.height, "fps": 6},
                "objects": {"track": ["person", "car"]},
            }),
        );
    }
    let config = json!({
        "mqtt": {"enabled": false},
        "detectors": {"onnx": {"type": "onnx"}},
        "model": {
            "model_type": "yolo-generic", "width": 640, "height": 640,
            "input_tensor": "nchw", "input_dtype": "float",
            "path": "/model.onnx", "labelmap_path": "/labelmap/coco-80.txt",
        },
        "record": {"enabled": true, "retain": {"days": 1, "mode": "all"}},
        "snapshots": {"enabled": true},
        "detect": {"enabled": true},
        "go2rtc": {"streams": streams},
        "cameras": list,
    });
    Ok(serde_json::to_string_pretty(&config)?)
}

/// Values worth keeping from `/api/stats`.
pub fn stats(text: &str) -> Vec<(&'static str, f64)> {
    let Ok(stats) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let mut values = Vec::new();
    if let Some(cameras) = stats["cameras"].as_object() {
        let field =
            |key: &str| -> Vec<f64> { cameras.values().filter_map(|c| c[key].as_f64()).collect() };
        values.push(("detections_per_s", field("detection_fps").iter().sum()));
        values.push(("skipped_frames_per_s", field("skipped_fps").iter().sum()));
        values.push(("analysed_frames_per_s", field("process_fps").iter().sum()));
    }
    if let Some(ms) = stats["detectors"]["onnx"]["inference_speed"].as_f64() {
        values.push(("inference_ms", ms));
    }
    values
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_camera_statistics() {
        let text = r#"{"cameras":{"a":{"detection_fps":1.5,"skipped_fps":0,"process_fps":6},
            "b":{"detection_fps":2.0,"skipped_fps":1,"process_fps":5}},
            "detectors":{"onnx":{"inference_speed":7.2}}}"#;
        let expected = [
            ("detections_per_s", 3.5),
            ("skipped_frames_per_s", 1.0),
            ("analysed_frames_per_s", 11.0),
            ("inference_ms", 7.2),
        ];
        assert_eq!(stats(text), expected);
        assert!(stats("starting").is_empty());
    }
}
