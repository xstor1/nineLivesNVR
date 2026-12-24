//! HLS playlists over recorded files.

use std::fmt::Write;

use index::Segment;

/// Neighbouring segments closer than this are shown as one recording.
const JOIN_MS: i64 = 1500;

/// Leaves out what no decoder can show: video before the first keyframe of
/// each connected run. The recorder starts a new file at that keyframe.
pub fn decodable(segments: Vec<Segment>) -> Vec<Segment> {
    let mut list: Vec<Segment> = Vec::with_capacity(segments.len());
    for s in segments {
        let connected = list.last().is_some_and(|p| p.continues_in(&s));
        if s.duration_ms > 0 && (s.key || connected) {
            list.push(s);
        }
    }
    list
}

/// Up to where the kinds of tracks change, for example because sound was switched
/// on. No player can go on beyond that; the page asks for the rest by itself.
pub fn alike(mut segments: Vec<Segment>) -> Vec<Segment> {
    let kinds = |s: &Segment| -> Vec<String> {
        let kind = |c: &str| c.chars().take(4).collect();
        s.codec.split(',').map(kind).collect()
    };
    if let Some(first) = segments.first().map(kinds) {
        let end = segments.iter().position(|s| kinds(s) != first);
        segments.truncate(end.unwrap_or(usize::MAX));
    }
    segments
}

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
    for s in segments {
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
    joined(segments.iter().map(|s| (s.start_ms, s.end_ms())))
}

fn joined(periods: impl Iterator<Item = (i64, i64)>) -> Vec<(i64, i64)> {
    let mut list: Vec<(i64, i64)> = Vec::new();
    for (start, end) in periods {
        match list.last_mut() {
            Some(last) if start - last.1 <= JOIN_MS => last.1 = last.1.max(end),
            _ => list.push((start, end)),
        }
    }
    list
}

/// Periods in which something the camera sent did not arrive. The picture stands
/// still there or falls apart.
pub fn damaged(segments: &[Segment]) -> Vec<(i64, i64)> {
    joined(segments.iter().filter_map(Segment::damaged))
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
            key: true,
            ..Segment::default()
        }
    }

    #[test]
    fn a_playlist_ends_where_sound_begins() {
        let with = |start, codec: &str| Segment {
            codec: codec.into(),
            ..seg(start, 1)
        };
        let list = vec![
            with(0, "avc1.640033"),
            with(10_000, "avc1.42C01F"),
            with(20_000, "avc1.640033,mp4a.40.2"),
            with(30_000, "avc1.640033"),
        ];
        let starts = |list: Vec<Segment>| list.iter().map(|s| s.start_ms).collect::<Vec<_>>();
        assert_eq!(starts(alike(list.clone())), [0, 10_000]);
        assert_eq!(starts(alike(list[2..].to_vec())), [20_000]);
        assert!(alike(Vec::new()).is_empty());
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
    fn video_without_a_keyframe_to_start_from_is_left_out() {
        let no_key = |start_ms, media_s| Segment {
            key: false,
            ..seg(start_ms, media_s)
        };
        let list = vec![
            no_key(0, 0),
            no_key(10_000, 10),
            seg(20_000, 20),
            no_key(30_000, 30),
            no_key(50_000, 0),
            seg(60_000, 10),
        ];
        let starts: Vec<_> = decodable(list).iter().map(|s| s.start_ms).collect();
        assert_eq!(starts, [20_000, 30_000, 60_000]);
    }

    #[test]
    fn small_gaps_are_joined() {
        let list = [seg(0, 0), seg(11_000, 0), seg(5000, 0), seg(40_000, 0)];
        assert_eq!(ranges(&list), [(0, 21_000), (40_000, 50_000)]);
        assert_eq!(ranges(&[]), []);
    }

    #[test]
    fn recordings_with_lost_packets_are_damaged() {
        let lost = |start_ms, lost_packets| Segment {
            lost_packets,
            ..seg(start_ms, 0)
        };
        let list = [
            lost(0, 0),
            lost(10_000, 1),
            lost(20_000, 900),
            lost(30_000, 0),
            lost(40_000, 2),
        ];
        assert_eq!(damaged(&list), [(10_000, 30_000), (40_000, 50_000)]);
        assert_eq!(ranges(&list), [(0, 50_000)]);
        let known = Segment {
            damage: Some((2000, 2500)),
            ..lost(10_000, 5)
        };
        assert_eq!(damaged(&[known]), [(12_000, 12_500)]);
    }
}
