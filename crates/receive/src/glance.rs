//! A short visit to a camera, to tell people whether its settings are right.

use super::*;

/// Long enough for a camera that sends a keyframe every ten seconds.
const LONGEST: Duration = Duration::from_secs(20);
/// Pictures are counted at least for this long.
const COUNTING: Duration = Duration::from_secs(2);

/// What a camera sends.
pub struct Glance {
    /// MP4 sample entry including the codec configuration.
    pub entry: Vec<u8>,
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    /// The first keyframe, as MP4 files have it.
    pub picture: Vec<u8>,
    /// Whether there is sound that can be recorded.
    pub sound: bool,
}

#[derive(Default)]
struct Visit {
    sound: bool,
    parameters: Option<(Vec<u8>, String, (u32, u32))>,
    picture: Option<Vec<u8>>,
    /// When the first picture came and what time it bears.
    first: Option<(Instant, i64)>,
    last: i64,
    frames: u32,
}

impl Sink for Visit {
    fn connecting(&mut self) {}

    fn hears(&mut self, parameters: Option<&AudioParameters>) {
        self.sound = parameters.is_some();
    }

    async fn frame(
        &mut self,
        frame: VideoFrame,
        parameters: Option<&VideoParameters>,
    ) -> Result<(), Failure> {
        if let Some(p) = parameters {
            let entry = p.mp4_sample_entry().build();
            let entry = entry.map_err(|_| Failure::Unsupported("the video is damaged".into()))?;
            self.parameters = Some((entry, p.rfc6381_codec().to_owned(), p.pixel_dimensions()));
        }
        let pts = frame.timestamp().timestamp();
        let (started, _) = *self.first.get_or_insert((Instant::now(), pts));
        self.last = self.last.max(pts);
        self.frames += 1;
        if self.picture.is_none() && frame.is_random_access_point() {
            self.picture = Some(frame.into_data());
        }
        if self.picture.is_some() && started.elapsed() >= COUNTING {
            return Err(Failure::Stopped);
        }
        Ok(())
    }

    async fn ended(&mut self, _: Option<&str>) -> Result<(), Failure> {
        Ok(())
    }
}

impl Visit {
    fn result(self) -> Option<Glance> {
        let (entry, codec, (width, height)) = self.parameters?;
        let ms = to_ms(self.last - self.first?.1);
        let gaps = f64::from(self.frames.saturating_sub(1));
        Some(Glance {
            entry,
            codec,
            width,
            height,
            fps: if ms > 0 {
                gaps * 1000.0 / ms as f64
            } else {
                0.0
            },
            picture: self.picture?,
            sound: self.sound,
        })
    }
}

/// Connects once, looks at a few seconds of video and leaves. The error is meant
/// for the owner of the camera.
pub async fn glance(stream: &Stream) -> Result<Glance, String> {
    let receiver = Receiver {
        name: "trial",
        stream,
        format: FrameFormat::MP4,
        sound: true,
    };
    let sessions = Arc::new(SessionGroup::default());
    let mut visit = Visit::default();
    let ended = timeout(
        LONGEST,
        receiver.receive(&sessions, &mut visit, &mut Hearing::default()),
    )
    .await;
    match ended {
        Ok(Failure::Temporary(text) | Failure::Refused(text) | Failure::Unsupported(text)) => {
            Err(text)
        }
        Ok(Failure::Stopped) | Err(_) => visit
            .result()
            .ok_or_else(|| "the camera sent no whole picture in 20 s".into()),
    }
}
