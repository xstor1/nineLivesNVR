/** A part of the picture of some moment, to look at and to compare. */

import { getGlimpse } from "./api.ts";
import { type Look, SIDE } from "./changes.ts";
import { taking } from "./glimpses.ts";
import { type Part, surroundings } from "./motion.ts";

export interface Sight extends Look {
  /** The part with some of what is around it. */
  url: string;
}

/** The recording that plays needs the connection, too. */
const inTurn = taking(4);
const [WIDTH, HEIGHT] = [320, 180];

/** Browsers decode a video only, so the single picture is a very short one. */
async function decoded(blob: Blob): Promise<{ video: HTMLVideoElement; done: () => void } | undefined> {
  const url = URL.createObjectURL(blob);
  const video = document.createElement("video");
  const done = () => {
    video.removeAttribute("src");
    video.load();
    URL.revokeObjectURL(url);
  };
  video.muted = true;
  video.playsInline = true;
  const ready = await new Promise<boolean>((end) => {
    const timer = setTimeout(() => end(false), 4000);
    const good = () => {
      clearTimeout(timer);
      end(true);
    };
    // Safari says that it has the picture before there is one to draw.
    if (video.requestVideoFrameCallback) video.requestVideoFrameCallback(good);
    else video.onloadeddata = good;
    video.onerror = () => {
      clearTimeout(timer);
      end(false);
    };
    video.src = url;
    void video.play().catch(() => {});
  });
  if (ready) return { video, done };
  done();
  return undefined;
}

function grey(context: CanvasRenderingContext2D): Float32Array {
  const { data } = context.getImageData(0, 0, SIDE, SIDE);
  return Float32Array.from({ length: SIDE * SIDE }, (_, i) => {
    const [r = 0, g = 0, b = 0] = [data[4 * i], data[4 * i + 1], data[4 * i + 2]];
    return 0.3 * r + 0.59 * g + 0.11 * b;
  });
}

function canvas(width: number, height: number): CanvasRenderingContext2D | undefined {
  const made = document.createElement("canvas");
  [made.width, made.height] = [width, height];
  const context = made.getContext("2d", { willReadFrequently: width === SIDE }) ?? undefined;
  if (context) context.imageSmoothingQuality = "high";
  return context;
}

/** Nothing if it was not recorded or cannot be shown here, or if nobody wants it any more when its turn comes. */
export async function sight(camera: string, ms: number, part: Part, wanted = () => true): Promise<Sight | undefined> {
  const found = await inTurn(async () => {
    if (!wanted()) return undefined;
    const glimpse = await getGlimpse(camera, ms);
    const picture = glimpse && (await decoded(glimpse.video));
    return picture && { ...picture, covers: glimpse.covers };
  });
  if (!found) return undefined;
  const { video, covers, done } = found;
  try {
    const [w, h] = [video.videoWidth, video.videoHeight];
    const [small, large] = [canvas(SIDE, SIDE), canvas(WIDTH, HEIGHT)];
    if (!small || !large || !w || !h) return undefined;
    small.drawImage(video, part.x * w, part.y * h, part.w * w, part.h * h, 0, 0, SIDE, SIDE);
    const inside = grey(small);
    small.drawImage(video, 0, 0, SIDE, SIDE);
    // What happens in the part is not around it.
    small.fillStyle = "#808080";
    small.fillRect(part.x * SIDE, part.y * SIDE, part.w * SIDE, part.h * SIDE);
    const rest = grey(small);
    const around = surroundings(part);
    large.drawImage(video, around.x * w, around.y * h, around.w * w, around.h * h, 0, 0, WIDTH, HEIGHT);
    return { covers, part: inside, rest, url: large.canvas.toDataURL("image/jpeg", 0.8) };
  } finally {
    done();
  }
}
