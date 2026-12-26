/** Cameras as people set them up. Passwords only go to the server, never back. */

import type { HomeState, Rehearsal } from "./home.ts";
import type { Areas, Points } from "./api.ts";
import { OWN_EVENTS, type OwnEvent } from "./own.ts";
import type { ObjectName } from "./events.ts";
import type { General, Keep } from "./settings.ts";

export interface DetectSetup {
  enabled?: boolean;
  objects?: ObjectName[];
  min_score?: number;
  fps?: number;
  motion_threshold?: number;
  /** The longer side as a part of the picture. */
  min_size?: number;
  only_zones?: boolean;
  recognise?: boolean;
  watch_view?: boolean;
  zones?: Areas["zones"];
  masks?: Points[];
  ignore?: { objects: ObjectName[]; area: Points }[];
}
export interface CameraSetup {
  name: string;
  title: string | null;
  groups: string[];
  enabled: boolean;
  /** Without the login. What looks like a password inside is replaced by "[hidden]". */
  main: string;
  sub: string | null;
  username: string | null;
  has_password: boolean;
  transport: "tcp" | "udp";
  keep_days: Keep | null;
  keep_motion_days: Keep | null;
  keep_events_days: Keep | null;
  detect: DetectSetup;
  ptz_port: number | null;
  /** What the camera notices itself and is asked for. */
  own_events: OwnEvent[] | null;
  own_events_port: number | null;
  /** Many cameras keep users of their own for ONVIF. */
  onvif_username: string | null;
  has_onvif_password: boolean;
  sound: boolean;
}
export interface Setup {
  cameras: CameraSetup[];
  /** What counts for a camera that says nothing else. */
  defaults: {
    keep_days: number | null;
    keep_motion_days: number | null;
    keep_events_days: number | null;
    detect: boolean; objects: ObjectName[]; min_score: number | null;
    fps: number; motion_threshold: number; min_size: number;
    /** Number plates, faces, cats or dogs are looked for at all. */
    recognise: boolean;
  };
}
export interface Group {
  name: string;
  cameras: string[];
}
/** Only what changes. `null` removes a setting. */
export type Patch = { [key: string]: unknown };

/** What a camera sends, or why it sends nothing. */
export type Seen =
  | { error: string }
  | { error?: undefined; codec: string; width: number; height: number; fps: number; picture: string; /** Such that it can be recorded. */ sound: boolean };
export interface Trial {
  main: Seen;
  sub: Seen | null;
}

/** What a camera told about itself. */
export interface Found {
  port: number;
  streams: { name: string; codec: string; width: number; height: number; url: string }[];
  turns: boolean;
  /** What it can tell about, if it says so. */
  own_events: OwnEvent[];
}

/** A camera that has answered in the network. */
export interface Nearby {
  host: string;
  /** Of ONVIF. */
  port: number;
  name: string | null;
  model: string | null;
  /** Of the camera that is recorded from there. */
  title: string | null;
}

/** What *Find streams* has to ask. */
export const hostOfNearby = (n: Nearby): string => (n.port === 80 ? n.host : `${n.host}:${n.port}`);

/** What it calls itself, without saying the same twice. */
export function aboutNearby(n: Nearby): { title: string; more: string } {
  const [name, model] = [n.name ?? "", n.model ?? ""];
  const title = name.toLowerCase().includes(model.toLowerCase()) ? name : model.toLowerCase().includes(name.toLowerCase()) ? model : `${name} ${model}`;
  return { title: title || n.host, more: title ? hostOfNearby(n) : "" };
}

/** New ones first, then by address. */
export function inOrder(found: Nearby[]): Nearby[] {
  const key = (n: Nearby) => n.host.split(".").reduce((sum, part) => sum * 256 + Number(part), 0);
  return found.toSorted((a, b) => Number(Boolean(a.title)) - Number(Boolean(b.title)) || key(a) - key(b));
}

/** The largest stream to record, and one that is large enough to see who is there. */
export function choose(streams: Found["streams"]): { main: string; sub: string } {
  const size = (s: Found["streams"][number]) => s.width * s.height;
  const video = streams.filter((s) => /^(h26[45]|mpeg4)$/i.test(s.codec) || !s.codec).sort((a, b) => size(b) - size(a));
  const main = video[0];
  const small = video.filter((s) => s.url !== main?.url && size(s) < size(main ?? s));
  const far = (s: Found["streams"][number]) => Math.abs(Math.log(Math.max(s.width, 1) / 640));
  const sub = small.sort((a, b) => far(a) - far(b))[0];
  return { main: main?.url ?? "", sub: sub?.url ?? "" };
}

export interface Candidate {
  name: string;
  title: string | null;
  host: string | null;
  groups: string[];
  possible: boolean;
  /** A camera with this name, or one at this address, exists here. */
  known: "name" | "device" | null;
  enabled: boolean;
  detect: boolean;
  objects: string[] | null;
  zones: number;
  masks: number;
  notes: string[];
}
export interface Candidates {
  cameras: Candidate[];
  /** How long recordings stay on all cameras, as in the settings. */
  storage: { keep_days?: number; keep_motion_days?: number; keep_events_days?: number };
  /** Variables of Frigate whose values are not in its file. */
  missing: string[];
}

/** The server says in words what is wrong. */
export class Refused extends Error {}

const send = <T>(method: string, path: string, body?: unknown, seconds = 15): Promise<T> =>
  sendTo(method, `/api/settings${path && `/${path}`}`, body, seconds);

/** Unlike other requests this one tells why something was refused. */
export async function sendTo<T>(method: string, url: string, body?: unknown, seconds = 15): Promise<T> {
  let response: Response;
  try {
    response = await fetch(url, {
      method,
      signal: AbortSignal.timeout(seconds * 1000),
      ...(body === undefined ? {} : { headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) }),
    });
  } catch {
    throw new Refused("the server does not answer, try again");
  }
  const answer = await response.json().catch(() => undefined);
  if (response.ok) return answer;
  if (response.status === 401) throw new Refused("you are logged out, reload the page");
  throw new Refused(answer?.error ?? "this did not work, try again");
}

/** Returns the end of the address, which nobody can read again later. */
export const makeLink = (id: string, days: number) =>
  sendTo<{ token: string; until_ms: number }>("POST", `/api/exports/${id}/link`, { days });
export const endLink = (id: string) => sendTo<void>("DELETE", `/api/exports/${id}/link`);

export const getSetup = () => send<Setup>("GET", "cameras");
export const addCamera = (camera: Patch) => send<Setup>("POST", "cameras", camera);
export const changeCamera = (name: string, patch: Patch) => send<Setup>("PATCH", `cameras/${name}`, patch);
export const removeCamera = (name: string) => send<Setup>("DELETE", `cameras/${name}`);
export const arrangeCameras = (names: string[]) => send<Setup>("PUT", "order", names);
/** With `was`, messages about a group follow it to its new name. */
export const saveGroups = (groups: (Group & { was?: string })[]) => send<Setup>("PUT", "groups", groups);
export const tryCamera = (camera: Patch, name?: string) => send<Trial>("POST", "try", { name, camera }, 40);
/** With the login for ONVIF if there is one, otherwise with that of the streams. */
export function findStreams(host: string, form: Pick<Form, "username" | "password" | "onvifUser" | "onvifPassword">, name?: string): Promise<Found> {
  const onvif = form.onvifUser.trim() !== "";
  const [username, password] = onvif ? [form.onvifUser, form.onvifPassword] : [form.username, form.password];
  return send<Found>("POST", "find", { host, username: username.trim(), password: password || undefined, name, onvif }, 40);
}
export const lookAround = async () => inOrder((await send<{ cameras: Nearby[] }>("POST", "nearby", {}, 20)).cameras);
export const readFrigate = (text: string, variables: Record<string, string>) =>
  send<Candidates>("POST", "frigate", { text, variables });
export const takeFrigate = (text: string, variables: Record<string, string>, take: string[]) =>
  send<Setup>("POST", "frigate", { text, variables, take });

/** The server begins with a small letter, a sentence on a page does not. */
export const sentence = (e: unknown): string => {
  const text = e instanceof Refused ? e.message : "this did not work, try again";
  return `${text.charAt(0).toUpperCase()}${text.slice(1)}${/[.?!]$/.test(text) ? "" : "."}`;
};

/** A name for files, made from what people call the camera. */
export function shortName(title: string, taken: string[]): string {
  const plain = title.normalize("NFD").replace(/\p{M}/gu, "");
  const base = plain.replace(/[^A-Za-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 40).toLowerCase() || "camera";
  const used = new Set(taken.map((t) => t.toLowerCase()));
  for (let i = 1; ; i++) {
    const name = i === 1 ? base : `${base}-${i}`;
    if (!used.has(name)) return name;
  }
}

/** Every group with its cameras, in the order in which they appear. */
export function groupsOf(cameras: { name: string; groups: string[] }[]): Group[] {
  const all = new Map<string, string[]>();
  for (const c of cameras) for (const g of c.groups) all.set(g, [...(all.get(g) ?? []), c.name]);
  return [...all].map(([name, cameras]) => ({ name, cameras }));
}

/** What a form holds; empty fields mean that nothing is set. */
export interface Form {
  title: string;
  name: string;
  groups: string[];
  main: string;
  sub: string;
  username: string;
  password: string;
  transport: "tcp" | "udp";
  /** Days, "auto", or empty to do as all cameras. */
  keep: string;
  motion: string;
  events: string;
  detect: boolean;
  objects: ObjectName[];
  /** In per cent, or empty to leave it to the model. */
  sure: string;
  /** Empty to do as all cameras. The size is in per cent. */
  fps: string;
  threshold: string;
  size: string;
  /** Number plates, faces, cats and dogs, if they are looked for at all. */
  recognise: boolean;
  /** Whether it is told when the camera is covered or turned. */
  watched: boolean;
  /** Where it takes orders to turn, or empty if it stands still. */
  turns: string;
  /** What the camera notices itself and is asked for, and where. */
  own: OwnEvent[];
  ownPort: string;
  onvifUser: string;
  onvifPassword: string;
  sound: boolean;
}

/** Where a camera is asked if nothing else is set. */
export const usualPort = (form: Pick<Form, "turns">): string => form.turns || "80";

/** A camera that stands still can tell what it notices all the same, at the port that was there. */
export function turning(form: Pick<Form, "turns" | "own" | "ownPort">, on: boolean): Pick<Form, "turns" | "ownPort"> {
  const { turns, own, ownPort } = form;
  if (on) return { turns: turns || ownPort || "80", ownPort };
  return { turns: "", ownPort: ownPort || (own.length && turns !== "80" ? turns : "") };
}

export function formOf(c: CameraSetup | undefined, defaults: Setup["defaults"]): Form {
  return {
    title: c?.title ?? c?.name ?? "",
    name: c?.name ?? "",
    groups: [...(c?.groups ?? [])],
    main: c?.main ?? "",
    sub: c?.sub ?? "",
    username: c?.username ?? "",
    password: "",
    transport: c?.transport ?? "tcp",
    keep: String(c?.keep_days ?? ""),
    motion: String(c?.keep_motion_days ?? ""),
    events: String(c?.keep_events_days ?? ""),
    detect: c?.detect.enabled ?? true,
    objects: [...(c?.detect.objects ?? defaults.objects)],
    sure: c?.detect.min_score === undefined ? "" : String(Math.round(c.detect.min_score * 100)),
    fps: String(c?.detect.fps ?? ""),
    threshold: String(c?.detect.motion_threshold ?? ""),
    recognise: c?.detect.recognise ?? true,
    watched: c?.detect.watch_view ?? true,
    turns: String(c?.ptz_port ?? ""),
    own: [...(c?.own_events ?? [])],
    ownPort: String(c?.own_events_port ?? ""),
    onvifUser: c?.onvif_username ?? "",
    onvifPassword: "",
    sound: c?.sound ?? false,
    size: c?.detect.min_size === undefined ? "" : String(Math.round(c.detect.min_size * 1000) / 10),
  };
}

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

/** What has to be sent to make a camera match the form. */
export function patchOf(form: Form, before: Form, isNew: boolean): Patch {
  const patch: Patch = {};
  const text = (key: string, now: string, was: string) => {
    if (now.trim() !== was.trim()) patch[key] = now.trim() || null;
  };
  if (isNew) patch.name = form.name;
  if (form.title.trim() !== before.title.trim()) patch.title = form.title.trim() || null;
  text("main", form.main, before.main);
  text("sub", form.sub, before.sub);
  text("username", form.username, before.username);
  // An empty field keeps the password. Nobody can see that there is one, so it says so beside.
  if (form.password) patch.password = form.password;
  if (form.transport !== before.transport) patch.transport = form.transport;
  if (!same(form.groups, before.groups)) patch.group = form.groups.length ? form.groups : null;
  for (const [key, field] of [["keep_days", "keep"], ["keep_motion_days", "motion"], ["keep_events_days", "events"]] as const) {
    const value = form[field].trim();
    if (value !== before[field]) patch[key] = value === "auto" ? value : value ? Number(value.replace(",", ".")) : null;
  }
  const detect: Patch = {};
  if (form.detect !== before.detect) detect.enabled = form.detect;
  if (form.recognise !== before.recognise) detect.recognise = form.recognise ? null : false;
  if (form.watched !== before.watched) detect.watch_view = form.watched ? null : false;
  if (!same([...form.objects].sort(), [...before.objects].sort())) detect.objects = form.objects;
  if (form.sure !== before.sure) detect.min_score = form.sure ? Number(form.sure) / 100 : null;
  for (const [key, field, whole] of [["fps", "fps", 1], ["motion_threshold", "threshold", 1], ["min_size", "size", 100]] as const) {
    const value = form[field].trim();
    if (value !== before[field]) detect[key] = value ? Number(value.replace(",", ".")) / whole : null;
  }
  if (form.turns !== before.turns) patch.ptz_port = form.turns ? Number(form.turns) : null;
  const sorted = (own: OwnEvent[]) => (Object.keys(OWN_EVENTS) as OwnEvent[]).filter((e) => own.includes(e));
  if (!same(sorted(form.own), sorted(before.own))) patch.own_events = form.own.length ? sorted(form.own) : null;
  if (form.ownPort.trim() !== before.ownPort) patch.own_events_port = form.ownPort.trim() ? Number(form.ownPort) : null;
  text("onvif_username", form.onvifUser, before.onvifUser);
  if (form.onvifPassword && form.onvifUser.trim()) patch.onvif_password = form.onvifPassword;
  if (form.sound !== before.sound) patch.sound = form.sound;
  if (Object.keys(detect).length) patch.detect = detect;
  return patch;
}

/** Moves one item of a list to another place. */
export function moved<T>(list: T[], from: number, to: number): T[] {
  const rest = list.filter((_, i) => i !== from);
  const item = list[from];
  if (item === undefined) return list;
  rest.splice(Math.min(Math.max(to, 0), rest.length), 0, item);
  return rest;
}

const CODECS: [RegExp, string][] = [
  [/^avc/, "H.264"],
  [/^h(vc|ev)/, "H.265"],
];
export const codecName = (codec: string): string => CODECS.find(([r]) => r.test(codec))?.[1] ?? codec;

/** What people should know about the streams before they save. */
export function advice(trial: Trial, sound: boolean): string[] {
  const { main, sub } = trial;
  const found: string[] = [];
  if (main.error === undefined && codecName(main.codec) === "H.265")
    found.push("Not every browser can play H.265. H.264 works everywhere.");
  if (sound && main.error === undefined && !main.sound)
    found.push("The main stream has no sound that can be recorded. If the camera has a microphone, switch it on there and choose AAC.");
  if (sub && sub.error === undefined && main.error === undefined) {
    if (sub.width * sub.height > 1920 * 1080)
      found.push("The second stream is very large, which costs power. Set the camera to something like 640×480 or 1280×720.");
    else if (sub.width * sub.height > main.width * main.height)
      found.push("The second stream is larger than the main one. Are the addresses swapped?");
  }
  if (sub === null) found.push("Without a second, smaller stream nothing is detected and the live view needs more power.");
  return found;
}

export const getGeneral = () => send<General>("GET", "");
export const saveGeneral = (patch: Patch) => send<General>("PATCH", "", patch);
export const setPerson = (name: string, change: { password?: string; role?: "admin" | "viewer"; cameras?: string[] | null }) =>
  send<General>("PUT", `users/${encodeURIComponent(name)}`, change);
/** What a phone needs to show codes: the key, and a picture of its address as an SVG path. */
export interface PhoneKey {
  key: string;
  address: string;
  size: number;
  path: string;
}
const codeOf = (name: string) => `users/${encodeURIComponent(name)}/code`;
export const offerCode = (name: string) => send<PhoneKey>("GET", codeOf(name));
export const setCode = (name: string, key: string, code: string) => send<General>("PUT", codeOf(name), { key, code });
export const removeCode = (name: string) => send<General>("DELETE", codeOf(name));
export const removePasskeys = (name: string) => send<General>("DELETE", `users/${encodeURIComponent(name)}/passkeys`);
export const removePerson = (name: string) => send<General>("DELETE", `users/${encodeURIComponent(name)}`);

/** Without a name it is a new one. */
export const saveRule = (name: string | undefined, patch: Patch) =>
  name === undefined
    ? send<General>("POST", "messages", patch)
    : send<General>("PATCH", `messages/${encodeURIComponent(name)}`, patch);
export const removeRule = (name: string) => send<General>("DELETE", `messages/${encodeURIComponent(name)}`);
/** Sends what happened in the last 24 hours. The language model may have to read all of it first. */
export const sendDay = (name: string) => send<unknown>("POST", `messages/${encodeURIComponent(name)}/day`, undefined, 100);
export const tryRule = (name: string) => send<unknown>("POST", `messages/${encodeURIComponent(name)}/try`);

export const getHome = () => send<HomeState>("GET", "home");
export const changeHome = (to: Partial<Pick<HomeState, "by" | "week" | "timezone">>) => send<HomeState>("PUT", "home", to);
/** Without an address it is the device that shows this page. */
export const addPhone = (phone: { name: string; address?: string }) => send<HomeState>("POST", "home/phones", phone);
export const removePhone = (name: string) => send<HomeState>("DELETE", `home/phones/${encodeURIComponent(name)}`);
/** What a rule would have sent in the last days. */
export const rehearse = (rule: Patch) => send<Rehearsal>("POST", "rehearse", rule);
