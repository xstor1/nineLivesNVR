//! HLS playlists over recorded files.

use std::fmt::Write;

use index::Segment;

/// Neighbouring segments closer than this are shown as one recording.
const JOIN_MS: i64 = 1500;

/// The files are used as they are: the header is announced as a part of the
/// first file of each connected run, the video as the rest of every file.
pub fn hls(segments: &[Segment]) -> String {
    let longest = segments.iter().map(|s| s.duration_ms).max().unwrap_or(0);
    let mut out = String::from("#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-PLAYLIST-TYPE:VOD\n");
    // Writing into a string cannot fail.
    let _ = writeln!(
        out,
        "#EXT-X-TARGETDURATION:{}",
        ((longest + 999) / 1000).max(1)
    );
    let mut previous: Option<&Segment> = None;
    for s in segments.iter().filter(|s| s.duration_ms > 0) {
        let connected = previous.is_some_and(|p| p.continues_in(s));
        if !connected {
            if previous.is_some() {
                out.push_str("#EXT-X-DISCONTINUITY\n");
            }
            let _ = writeln!(
                out,
                "#EXT-X-MAP:URI=\"segments/{}.mp4\",BYTERANGE=\"{}@0\"",
                s.start_ms, s.init_len
            );
        }
        let time = jiff::Timestamp::from_millisecond(s.start_ms).unwrap_or_default();
        let _ = writeln!(
            out,
            "#EXT-X-PROGRAM-DATE-TIME:{time:.3}\n#EXTINF:{:.3},\n#EXT-X-BYTERANGE:{}@{}\nsegments/{}.mp4",
            s.duration_ms as f64 / 1000.0,
            s.bytes - s.init_len,
            s.init_len,
            s.start_ms
        );
        previous = Some(s);
    }
    out.push_str("#EXT-X-ENDLIST\n");
    out
}

/// Periods with a recording, as pairs of start and end.
pub fn ranges(segments: &[Segment]) -> Vec<(i64, i64)> {
    let mut list: Vec<(i64, i64)> = Vec::new();
    for s in segments {
        match list.last_mut() {
            Some(last) if s.start_ms - last.1 <= JOIN_MS => last.1 = last.1.max(s.end_ms()),
            _ => list.push((s.start_ms, s.end_ms())),
        }
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(start_ms: i64, media_s: i64) -> Segment {
        Segment {
            start_ms,
            duration_ms: 10_000,
            media_start: media_s * 90_000,
            media_duration: 900_000,
            bytes: 5000,
            init_len: 700,
            ..Segment::default()
        }
    }

    #[test]
    fn header_is_repeated_only_after_a_break() {
        let text = hls(&[seg(0, 0), seg(10_000, 10), seg(50_123, 0)]);
        assert_eq!(text.matches("#EXT-X-MAP").count(), 2);
        assert_eq!(text.matches("#EXT-X-DISCONTINUITY").count(), 1);
        assert!(text.contains("#EXT-X-TARGETDURATION:10\n"));
        assert!(
            text.contains(
                "#EXT-X-DISCONTINUITY\n\
             #EXT-X-MAP:URI=\"segments/50123.mp4\",BYTERANGE=\"700@0\"\n\
             #EXT-X-PROGRAM-DATE-TIME:1970-01-01T00:00:50.123Z\n\
             #EXTINF:10.000,\n#EXT-X-BYTERANGE:4300@700\nsegments/50123.mp4\n"
            ),
            "{text}"
        );
    }

    #[test]
    fn small_gaps_are_joined() {
        let list = [seg(0, 0), seg(11_000, 0), seg(5000, 0), seg(40_000, 0)];
        assert_eq!(ranges(&list), [(0, 21_000), (40_000, 50_000)]);
        assert_eq!(ranges(&[]), []);
    }
}
