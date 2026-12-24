/**
 * Live video over a WebSocket, played through Media Source Extensions.
 *
 * It can also stand still: then the server sends only key frames, one in a second or a few, which costs a tenth or less.
 * When it is to move again, the server sends what was left out since the last one, so it moves at once.
 */

export type LiveState = "loading" | "playing" | "unavailable" | "unsupported";

const CODECS = ["avc1.640029", "avc1.64002A", "avc1.640033", "hvc1.1.6.L153.B0"];
/** Asked for only by who listens. go2rtc makes FLAC of what browsers cannot play. */
const SOUND = ["mp4a.40.2", "mp4a.40.5", "flac"];
const RETRY_MS = 5000;
/** A viewer further behind than this is moved to the present. */
const MAX_DELAY_S = 4;
/** Kept ahead of the picture, so that an uneven network does not make it stutter. */
const RESERVE_S = 0.5;
const KEEP_S = 20;
const MAX_QUEUE = 400;

type Source = typeof MediaSource;

export interface Live {
  stop(): void;
  setStill(still: boolean): void;
}

export function watch(
  video: HTMLVideoElement,
  camera: string,
  full: boolean,
  still: boolean,
  sound: boolean,
  report: (state: LiveState) => void,
): Live {
  const Source: Source | undefined =
    (window as unknown as { ManagedMediaSource?: Source }).ManagedMediaSource ?? window.MediaSource;
  if (!Source) {
    report("unsupported");
    return { stop() {}, setStill() {} };
  }
  let stopped = false;
  let retry: number | undefined;
  let close = () => {};
  let tell = () => {};

  const connect = () => {
    report("loading");
    const media = new Source();
    const url = URL.createObjectURL(media);
    const socket = new WebSocket(
      `${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/api/cameras/${camera}/live${full ? "?full=true" : ""}`,
    );
    socket.binaryType = "arraybuffer";
    let buffer: SourceBuffer | undefined;
    let queue: ArrayBuffer[] = [];
    let ended = false;
    let greeted = false;
    /** This camera sends key frames too rarely to stand still. */
    let always = false;

    const hold = () => video.pause();
    const end = (state: LiveState) => {
      if (ended) return;
      ended = true;
      video.removeEventListener("waiting", hold);
      socket.close();
      video.removeAttribute("src");
      video.load();
      URL.revokeObjectURL(url);
      if (stopped) return;
      report(state);
      if (state !== "unsupported") retry = window.setTimeout(connect, RETRY_MS);
    };
    close = () => end("loading");
    tell = () => {
      // The first message says it by itself.
      if (greeted && socket.readyState === WebSocket.OPEN) socket.send(JSON.stringify({ still }));
      feed();
    };

    const feed = () => {
      if (!buffer || buffer.updating || media.readyState !== "open") return;
      try {
        const have = video.buffered;
        const newest = have.length ? have.end(have.length - 1) : 0;
        if (have.length && newest - have.start(0) > 2 * KEEP_S) {
          buffer.remove(0, newest - KEEP_S);
          return;
        }
        const start = have.length ? have.start(have.length - 1) : 0;
        if (have.length && still && !always && !queue.length) {
          video.pause();
          // Just before the end is the newest picture.
          const last = Math.max(start, newest - 0.01);
          if (last - video.currentTime > 0.02) video.currentTime = last;
          return;
        }
        // Between the key frames of a video that stood still there is nothing to play.
        if (have.length && (newest - video.currentTime > MAX_DELAY_S || video.currentTime < start)) {
          video.currentTime = Math.max(start, newest - RESERVE_S);
        }
        // Muted video may start by itself; if not, the picture just stays still.
        if ((!still || always) && video.paused && newest - video.currentTime >= RESERVE_S) video.play().catch(() => {});
        const next = queue.shift();
        if (next) buffer.appendBuffer(next);
      } catch {
        end("unavailable");
      }
    };

    const greet = () => {
      if (socket.readyState !== WebSocket.OPEN || media.readyState !== "open") return;
      const playable = [...CODECS, ...(sound ? SOUND : [])].filter((c) => Source.isTypeSupported(`video/mp4; codecs="${c}"`));
      greeted = true;
      socket.send(JSON.stringify({ type: "mse", value: playable.join(), still }));
    };
    media.addEventListener("sourceopen", greet, { once: true });
    socket.onopen = greet;
    socket.onclose = () => end("unavailable");
    socket.onmessage = ({ data }) => {
      if (typeof data === "string") {
        const message = JSON.parse(data) as { type: string; value: string };
        if (message.type === "moving" || message.type === "still") {
          always = message.type === "moving";
          return;
        }
        if (message.type !== "mse") return end("unavailable");
        if (!Source.isTypeSupported(message.value)) return end("unsupported");
        buffer = media.addSourceBuffer(message.value);
        buffer.mode = "segments";
        buffer.addEventListener("updateend", feed);
        report("playing");
        return;
      }
      queue.push(data as ArrayBuffer);
      // The tab cannot keep up. Pieces cannot be skipped, so start again.
      if (queue.length > MAX_QUEUE) {
        queue = [];
        return end("unavailable");
      }
      feed();
    };
    video.disableRemotePlayback = true;
    video.src = url;
    video.addEventListener("waiting", hold);
  };

  connect();
  return {
    stop() {
      stopped = true;
      window.clearTimeout(retry);
      close();
    },
    setStill(wanted) {
      if (wanted === still) return;
      still = wanted;
      tell();
    },
  };
}
