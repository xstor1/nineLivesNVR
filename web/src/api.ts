import type { UpdateState } from "./update.ts";
import type { ObjectName } from "./events.ts";
import type { OwnEvent } from "./own.ts";
import type { Part as Place } from "./motion.ts";
import type { Range } from "./time.ts";
import type { By } from "./home.ts";
import type { Bookmark, ProgramKey } from "./bookmarks.ts";
import type { Deed, LogPage } from "./log.ts";
import { bytesOf, spotPicture } from "./spot.ts";
import { extended } from "./together.ts";

export interface Session {
  app: string;
  login_required: boolean;
  user: string | null;
  /** May look, but change nothing. */
  watches: boolean;
  /** Sees only some of the cameras. */
  limited: boolean;
  /** Somebody can log in with a passkey. */
  passkeys: boolean;
}

export interface Camera {
  name: string;
  title: string;
  /** Cameras with the same one can be shown together. */
  groups: string[];
  /** It can be turned from the page. */
  turns: boolean;
  /** Its sound is recorded and can be heard. */
  sound: boolean;
  state: "connecting" | "recording" | "waiting";
  error: string | null;
  /** Whole pictures are missing because data gets lost on the way. */
  damaged: boolean;
  last_frame_ms: number | null;
  /** Start of the oldest and end of the newest recording. */
  oldest_ms: number | null;
  newest_ms: number | null;
  width: number;
  height: number;
  /** What it notices itself. Missing if nobody wants to know. */
  own_events: { on: boolean; error: string | null; /** What it told last, and when. */ last: [OwnEvent, number] | null } | null;
  /** Missing if the camera is not meant to be analysed. */
  detect: { state: "connecting" | "running" | "waiting"; error: string | null; zones: string[]; /** Whether one of them measures speed. */ speeds?: boolean; /** What is looked for. */ objects: ObjectName[]; /** When there was motion for the last time, 0 for never. */ motion_ms: number; /** What it sees right now. */ present: ObjectName[]; /** Since when it has shown something else than usual, as if covered or turned. */ unusual_ms: number | null } | null;
}

/** Something the analysis has found. */
export interface Found {
  id: number;
  camera: string;
  object: ObjectName;
  start_ms: number;
  /** When it was seen for the last time so far. */
  last_ms: number;
  /** Missing while it goes on. */
  end_ms: number | null;
  score: number;
  best_ms: number;
  /** Where it was in the picture then, from 0 to 1. */
  area?: { x: number; y: number; w: number; h: number };
  zones: string[];
  /** The highest one, where that is measured. */
  speed?: { kmh: number; zone: string } | null;
  /** Added by a language model some time after the end. */
  /** How well it fits the question, only for searching. */
  likeness?: number;
  description: { text: string; /** The model sees the object, too. */ confirmed: boolean } | null;
  recognised: {
    /** There is a picture of a face, or of a cat or a dog. */
    face: boolean;
    person: number | null;
    name: string | null;
    plate: string | null;
    plate_name: string | null;
  };
}

export interface Overview {
  now_ms: number;
  /** The commit it was made from, if that is known. */
  version: string | null;
  /** A newer one, for those who may start the update. */
  update: string | null;
  recorder: { running: boolean; seen_ms: number; /** Null for those who see only some cameras. */ free_bytes: number | null; error: string | null };
  /** Missing if detection is switched off. */
  analyzer: {
    running: boolean;
    seen_ms: number;
    error: string | null;
    /** Questions are answered. */
    search: boolean;
    /** Pictures that cannot be found yet. Null for those who see only some cameras. */
    search_waiting: number | null;
    /** Whether the language model works, missing if there is none. */
    describe: boolean | null;
    /** Whether they are looked for. */
    faces: boolean;
    /** Which cat or dog it is. */
    pets?: boolean;
    plates: boolean;
  } | null;
  /** Events that this person has not seen; at most 100 are counted. */
  new: { until_ms: number; count: number } | null;
  /** Missing for people who see only some cameras. */
  mode: {
    away: boolean;
    since_ms: number;
    /** Until then only failures are told. */
    quiet_until_ms: number | null;
    /** A message depends on whether somebody is at home. */
    matters: boolean;
    /** What switches it. */
    by: By;
    /** When the last one left, while nobody is at home. */
    left_ms: number | null;
    /** The last time that nobody was. */
    past_ms: [from: number, to: number] | null;
  } | null;
  /** Parts of recordings can be kept on the server. */
  exports: boolean;
  /** Shares of the computer in use, null while unknown. The disk is that of the recordings. Missing for those who see only some cameras. */
  load: { cpu: number | null; gpu: number | null; disk: number | null } | null;
  cameras: Camera[];
}

export class HttpError extends Error {
  status: number;
  constructor(status: number) {
    super(`HTTP ${status}`);
    this.status = status;
  }
}

export async function request(path: string, init?: RequestInit): Promise<Response> {
  const response = await fetch(path, { signal: AbortSignal.timeout(15_000), ...init });
  if (!response.ok) throw new HttpError(response.status);
  return response;
}

export const getSession = async (): Promise<Session> => (await request("/api/session")).json();
export const getOverview = async (): Promise<Overview> => (await request("/api/cameras")).json();

export async function markSeen(until_ms: number): Promise<void> {
  await request("/api/seen", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ until_ms }),
  });
}

/** A pause ends at a time, 0 ends it now. */
export async function setMode(to: { away?: boolean; quiet_until_ms?: number }): Promise<Overview["mode"]> {
  const response = await request("/api/mode", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(to),
  });
  return response.json();
}

/** Speeds go from -1 to 1. A camera moves for two seconds unless the order comes again. */
export type Turn = { move: { pan?: number; tilt?: number; zoom?: number } } | "stop" | { preset: string } | { save: string };
const turnUrl = (camera: string): string => `/api/cameras/${camera}/turn`;
export async function turn(camera: string, order: Turn): Promise<void> {
  await request(turnUrl(camera), {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(order),
  });
}
/** What the camera shows now is right, although it is new. */
export async function acceptView(camera: string): Promise<void> {
  await request(`/api/cameras/${camera}/view`, { method: "POST" });
}
export const getPresets = async (camera: string): Promise<{ token: string; name: string }[]> =>
  (await (await request(turnUrl(camera))).json()).presets;

/** Fails with 428 if a code from the phone is needed as well. */
export async function logIn(name: string, password: string, code?: string): Promise<void> {
  await request("/api/login", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ name, password, code }),
  });
}

export async function logOut(): Promise<void> {
  await request("/api/logout", { method: "POST" });
}

/** Players report fractions of a millisecond, the server takes whole ones. */
const period = (from: number, to: number) => `from=${Math.floor(from)}&to=${Math.ceil(to)}`;

export interface Recorded {
  ranges: Range[];
  /** Where packets were lost, so that the picture stands still or falls apart. */
  damaged: Range[];
}

export async function getRecorded(camera: string, from: number, to: number): Promise<Recorded> {
  return (await request(rangesUrl(camera, from, to))).json();
}
/** A file that is being written still grows, and its index may be late. */
const GROWS = 3 * 60_000;
/** What was recorded in this time, if it is known already how it was at the moment `asked`. */
export async function getNewer(known: Recorded, camera: string, asked: number, [from, to]: Range): Promise<Recorded> {
  const since = Math.max(from, asked - GROWS);
  return since < to ? extended(known, await getRecorded(camera, since, to), since) : known;
}
export const getRanges = async (camera: string, from: number, to: number): Promise<Range[]> =>
  (await getRecorded(camera, from, to)).ranges;

export const rangesUrl = (camera: string, from: number, to: number): string =>
  `/api/cameras/${camera}/recordings?${period(from, to)}`;

/** When something moved in a part of the picture. `since_ms` is missing if nothing was ever remembered. */
export async function getMotion(camera: string, part: Place, [from, to]: Range): Promise<{ ranges: Range[]; since_ms: number | null }> {
  const place = `x=${part.x}&y=${part.y}&w=${part.w}&h=${part.h}`;
  return (await request(`/api/cameras/${camera}/motion?${period(from, to)}&${place}`)).json();
}

export const playlistUrl = (camera: string, from: number, to: number): string =>
  `/api/cameras/${camera}/playlist.m3u8?${period(from, to)}`;

/** What the camera saw around a moment, and for which time that picture stands. Nothing if it was not recorded. */
export async function getGlimpse(camera: string, ms: number): Promise<{ covers: Range; video: Blob } | undefined> {
  const response = await request(`/api/cameras/${camera}/glimpse.mp4?at=${Math.floor(ms)}`).catch((e: unknown) => {
    if (e instanceof HttpError && e.status === 404) return undefined;
    throw e;
  });
  if (!response) return undefined;
  const [from = 0, to = 0] = (response.headers.get("x-covers") ?? "").split("-").map(Number);
  return { covers: [from, to], video: await response.blob() };
}

export const clipUrl = (camera: string, from: number, to: number): string =>
  `/api/cameras/${camera}/clip.mp4?${period(from, to)}`;
/** To show it here. The log of who did what tells this from a download. */
export const previewUrl = (camera: string, from: number, to: number): string => `${clipUrl(camera, from, to)}&play=1`;

export interface Page {
  events: Found[];
  /** Pass it as `before` to get older ones. */
  next: string | null;
}

/** What was worth knowing, chosen and shortened by the language model. */
export interface Highlight {
  text: string;
  event: Found;
}
export interface Summary {
  highlights: Highlight[];
  /** There was more than the model can read at once. Missing if there was too little to choose from. */
  left_out?: boolean;
}
/** The model may be busy with the question of somebody else for 30 s, and read a long time for 50 s. */
export async function getSummary(query: string): Promise<Summary> {
  return (await request(`/api/summary?${query}`, { signal: AbortSignal.timeout(85_000) })).json();
}

/** Newest first. With `after` (an event as `START-ID`) those that follow it, oldest first. */
export async function getEvents(
  query: string,
  more: { before?: string; after?: string; words?: string; limit?: number } = {},
): Promise<Page> {
  const values = new URLSearchParams(query);
  for (const [name, value] of Object.entries(more)) if (value) values.set(name, String(value));
  const spot = values.get("spot");
  if (spot === null) return (await request(`/api/events?${values}`)).json();
  values.delete("spot");
  const picture = spotPicture(spot);
  if (!picture) throw new HttpError(410);
  const headers = { "Content-Type": "image/jpeg" };
  return (await request(`/api/events/alike?${values}`, { method: "POST", headers, body: bytesOf(picture) })).json();
}

export const getEvent = async (id: number): Promise<Found> => (await (await request(`/api/events/${id}`)).json()).event;

/** Events that touch each other on the time bar. */
export interface Mark {
  from_ms: number;
  to_ms: number;
  count: number;
  objects: ObjectName[];
  /** At least one of them is not doubted. */
  sure: boolean;
}
export async function getMarks(camera: string, from: number, to: number): Promise<Mark[]> {
  return (await (await request(`/api/events/marks?camera=${camera}&${period(from, to)}`)).json()).marks;
}

export interface Usage {
  name: string;
  /** Missing if the camera is no longer in the configuration. */
  title: string | null;
  bytes: number;
  /** Recorded in the last 24 hours. */
  day_bytes: number;
  /** How much of them there is a recording of. */
  day_ms: number;
  oldest_ms: number;
  keep_days: number | null;
  keep_motion_days: number | null;
  keep_events_days: number | null;
}
export interface Storage {
  cameras: Usage[];
  /** The most that recordings may take. */
  max_bytes: number | null;
  /** This much of the disk is left alone. */
  min_free_bytes: number;
}
export const getStorage = async (): Promise<Storage> => (await request("/api/storage")).json();

/** One value for each part of the time, missing where nothing was measured. */
export type Series = (number | null)[];
/** Shares are from 0 to 1, amounts in bytes, `network` in bits per second. */
type Measured = "cpu" | "temperature" | "memory" | "network" | "gpu" | "gpu_memory" | "decoder" | "gpu_temperature";
type OfDisk = "busy" | "read" | "write";
export interface System {
  from_ms: number;
  step_ms: number;
  processors: number;
  memory_bytes: number;
  card: { name: string; memory_bytes: number | null; watts: number | null } | null;
  now: Record<Measured, number | null>;
  series: Record<Measured, Series>;
  disks: {
    /** What is on it. */
    uses: ("recordings" | "data" | "exports")[];
    total_bytes: number;
    free_bytes: number;
    /** Errors of the last week that the system has seen. */
    faults: { count: number; last_ms: number; kind: "timeout" | "media" | "link" | "files" } | null;
    now: Record<OfDisk, number | null>;
    series: Record<OfDisk, Series>;
  }[];
  /** The largest share of the memory for waiting video that any camera needed. */
  buffer: { since_ms: number; fullest: number; at_ms: number } | null;
  processes: { name: "record" | "analyze" | "api"; running: boolean; cpu: number | null; memory_bytes: number | null }[];
  /** Averages of the last minute. */
  cameras: {
    name: string;
    title: string;
    fps: number | null;
    bits_per_s: number | null;
    /** Packets in the last hour. */
    lost: number | null;
    /** Pictures chosen for the analysis, and how many of them the model has seen or nobody has. */
    watched_fps: number | null;
    model_fps: number | null;
    dropped_fps: number | null;
  }[];
}
/** Packets lost by each camera, in steps of time. */
export interface Losses {
  from_ms: number;
  step_ms: number;
  cameras: { name: string; title: string; lost: number[] }[];
}
export const getLosses = async (): Promise<Losses> => (await request("/api/system/losses")).json();
export const getUpdate = async (): Promise<UpdateState> => (await request("/api/settings/update")).json();
/** Asks for the newest version, or only whether there is one. */
export async function askUpdate(start: boolean): Promise<UpdateState> {
  const response = await request("/api/settings/update", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ start }),
  });
  return response.json();
}

export const getSystem = async (minutes: number): Promise<System> => (await request(`/api/system?minutes=${minutes}`)).json();

/** Points from 0 to 1, measured from the left top corner of the picture. */
export type Points = [x: number, y: number][];
export interface Areas {
  zones: { name: string; area: Points; stay_s?: number; /** From the first corner to the second and on to the third. */ size_m?: [number, number]; /** What these metres are for, if not the zone itself. */ scale?: Points }[];
  /** Nothing is looked for here. */
  masks: Points[];
  /** Only these objects are not looked for here. */
  ignore: Ignored[];
  only_zones: boolean;
}
export interface Ignored {
  objects: ObjectName[];
  area: Points;
}
/** Something that was doubted again and again at the same place. */
export interface Mistake extends Ignored {
  camera: string;
  object: ObjectName;
  count: number;
  first_ms: number;
  last_ms: number;
  /** One of them, for its picture. */
  event: number;
}
export const getMistakes = async (): Promise<Mistake[]> => (await request("/api/settings/mistakes")).json();
export const getAreas = async (camera: string): Promise<Areas> => (await request(`/api/cameras/${camera}/areas`)).json();

/** How many events began in a part of the time, counted from the first one. */
export interface Part {
  camera: string;
  part: number;
  count: number;
}
export async function getActivity(query: string, from: number, to: number, step: number): Promise<Part[]> {
  return (await (await request(`/api/activity?${query}&${period(from, to)}&step=${step}`)).json()).parts;
}

/** Changes with the moment of the best picture, so that a better one is loaded. */
export const thumbnailUrl = (e: Found): string => `/api/events/${e.id}/thumbnail.jpg?${e.best_ms}-${Math.round(e.score * 1000)}`;

/** A part of a recording that is kept until somebody deletes it. */
export interface Export {
  id: string;
  camera: string;
  /** What the camera was called then. */
  title: string;
  /** Given by a person. */
  name: string | null;
  start_ms: number;
  end_ms: number;
  created_ms: number;
  bytes: number;
  picture: boolean;
  /** From 0 to 1, less while it is being made. */
  done: number;
  error: string | null;
  /** So many times faster than it was, for fast motion. */
  speed: number | null;
  /** So much was already deleted or damaged when it was saved. */
  missing_ms: number;
  /** For so long the picture stands still or falls apart. */
  damaged_ms: number;
  /** Until when somebody with a link can watch it. */
  link_until_ms: number | null;
}
/** What somebody with a link gets to know. */
export type SharedExport = Pick<
  Export,
  "title" | "name" | "start_ms" | "end_ms" | "bytes" | "picture" | "speed" | "missing_ms" | "damaged_ms"
> & { until_ms: number };
const JSON_BODY = { "Content-Type": "application/json" };
const exportUrl = (id: string): string => `/api/exports/${id}`;
export const exportVideoUrl = (id: string): string => `${exportUrl(id)}/video.mp4`;
export const exportFileUrl = (id: string): string => `${exportVideoUrl(id)}?download=1`;
export const exportPictureUrl = (id: string): string => `${exportUrl(id)}/picture`;

export const getExports = async (): Promise<Export[]> => (await (await request("/api/exports")).json()).exports;

export async function createExport(camera: string, from: number, to: number, speed = 1): Promise<string> {
  const body = JSON.stringify({ camera, from: Math.floor(from), to: Math.ceil(to), speed: speed > 1 ? speed : undefined });
  return (await (await request("/api/exports", { method: "POST", headers: JSON_BODY, body })).json()).id;
}
export async function setExportPicture(id: string, picture: Blob): Promise<void> {
  await request(exportPictureUrl(id), { method: "PUT", body: picture });
}
export async function renameExport(id: string, name: string): Promise<void> {
  await request(exportUrl(id), { method: "PATCH", headers: JSON_BODY, body: JSON.stringify({ name }) });
}
export const sharedUrl = (token: string, part = ""): string => `/api/shared/${encodeURIComponent(token)}${part && `/${part}`}`;
export const getShared = async (token: string): Promise<SharedExport> => (await request(sharedUrl(token))).json();
export async function deleteExport(id: string): Promise<void> {
  await request(exportUrl(id), { method: "DELETE" });
}

/** The latest first. */
export async function getBookmarks({ camera, from = 0, to }: { camera?: string; from?: number; to?: number }): Promise<{ bookmarks: Bookmark[]; more: boolean }> {
  const wanted = new URLSearchParams({ from: String(Math.floor(from)) });
  if (camera !== undefined) wanted.set("camera", camera);
  if (to !== undefined) wanted.set("to", String(Math.ceil(to)));
  return (await request(`/api/bookmarks?${wanted}`)).json();
}
export async function addBookmark(camera: string, text: string, at: number): Promise<void> {
  const body = JSON.stringify({ camera, text, start_ms: Math.floor(at) });
  await request("/api/bookmarks", { method: "POST", headers: JSON_BODY, body });
}
export async function deleteBookmark(id: number): Promise<void> {
  await request(`/api/bookmarks/${id}`, { method: "DELETE" });
}

/** The latest first. No deeds stand for all. */
export async function getLog(deeds: Deed[], before?: number): Promise<LogPage> {
  const wanted = new URLSearchParams({ kinds: deeds.join(",") });
  if (before !== undefined) wanted.set("before", String(before));
  return (await request(`/api/settings/log?${wanted}`)).json();
}
export const getKeys = async (): Promise<ProgramKey[]> => (await (await request("/api/settings/keys")).json()).keys;
/** Returns the key, which nobody can read again later. */
export async function addKey(name: string, reads: boolean, switches: boolean, cameras: string[] | null): Promise<string> {
  const body = JSON.stringify({ name, reads, switches, cameras });
  return (await (await request("/api/settings/keys", { method: "POST", headers: JSON_BODY, body })).json()).key;
}
export async function deleteKey(name: string): Promise<void> {
  await request(`/api/settings/keys/${encodeURIComponent(name)}`, { method: "DELETE" });
}
