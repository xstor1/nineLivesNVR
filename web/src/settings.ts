/** Settings of the whole program, and how they turn into a form and back. */

import type { ObjectName } from "./events.ts";
import type { Rule } from "./messages.ts";
import type { Patch } from "./setup.ts";
import { size } from "./storage.ts";
import { when } from "./time.ts";

/** "auto" or a number of days. */
export type Keep = "auto" | number;

export interface Values {
  storage?: {
    keep_days?: Keep;
    keep_motion_days?: Keep;
    keep_events_days?: Keep;
    before_event_s?: number;
    after_event_s?: number;
    min_free_gb?: number;
    max_gb?: number;
    backup?: boolean;
  };
  detect?: {
    enabled?: boolean;
    objects?: ObjectName[];
    min_score?: number;
    min_scores?: Partial<Record<ObjectName, number>>;
    fps?: number;
    motion_threshold?: number;
    min_size?: number;
    keep_days?: number;
  };
  search?: { enabled?: boolean };
  recognise?: { plates?: boolean; faces?: boolean; pets?: boolean };
  describe?: { enabled?: boolean; server?: string; model?: string };
  /** Of the address only where it leads. */
  alive?: { enabled?: boolean; host?: string };
  /** Of the password only that there is one. */
  mqtt?: { enabled?: boolean; server?: string; username?: string; password?: true; encrypted?: boolean; certificate?: string; topic?: string; discovery?: boolean };
  /** The same holds for this password. */
  copies?: { enabled?: boolean; url?: string; username?: string; password?: true; keep_days?: number; max_mbit?: number };
}

/** How it goes with the copies in another place. */
export interface Copies {
  /** The end of the last recording that was copied since the program started. */
  time_ms: number | null;
  error: string | null;
  /** Something could be written there. */
  works: boolean;
  bytes: number;
  oldest_ms: number | null;
}

/** The copy of settings, names and events on the disk with the recordings. */
export interface Backup {
  time_ms: number | null;
  error: string | null;
  same_disk: boolean;
}

export interface General {
  /** What is set. Everything else follows the defaults. */
  values: Values;
  defaults: {
    storage: Required<Omit<NonNullable<Values["storage"]>, "max_gb">> & { max_gb: number | null };
    detect: { enabled: boolean; objects: ObjectName[]; min_score: number | null; fps: number; motion_threshold: number; min_size: number; keep_days: number };
    mqtt: { topic: string };
    copies: { keep_days: number; max_mbit: number };
  };
  copies: Copies | null;
  backup: Backup | null;
  messages: Rule[];
  notices: {
    /** What became of the last message, by name. */
    sent: Record<string, { time_ms: number; error: string | null } | undefined>;
    mqtt: { connected: boolean; error: string | null } | null;
    /** The last sign of life, and why there is none now. */
    alive: { time_ms: number | null; error: string | null };
  };
  /** `cameras` are the only ones a viewer sees, `null` stands for all. */
  users: { name: string; role: "admin" | "viewer"; cameras: string[] | null; /** A code from the phone is needed to log in. */ code: boolean; /** So many devices log in without the password. */ passkeys: number }[];
  /** Whether anything is detected on any camera. */
  detects: boolean;
  fixed: { recordings: string; data: string; exports: string | null; listen: string; https: boolean };
}

/** What a form holds. An empty text means that nothing is set. */
export interface GeneralForm {
  keep: string;
  motion: string;
  events: string;
  before: string;
  after: string;
  free: string;
  most: string;
  backup: boolean;
  detect: boolean;
  objects: ObjectName[];
  sure: string;
  /** Per cent for single kinds of objects. */
  sures: Partial<Record<ObjectName, string>>;
  fps: string;
  threshold: string;
  /** Per cent of the picture. */
  size: string;
  known: string;
  search: boolean;
  plates: boolean;
  faces: boolean;
  pets: boolean;
  describe: boolean;
  server: string;
  model: string;
  alive: boolean;
  /** Empty means that the known one stays. */
  aliveUrl: string;
  mqtt: boolean;
  broker: string;
  mqttUser: string;
  /** Empty means that the known one stays. */
  mqttPassword: string;
  mqttEncrypted: boolean;
  /** Of the broker, if no usual authority has signed it. */
  mqttCertificate: string;
  topic: string;
  discovery: boolean;
  copies: boolean;
  copiesUrl: string;
  copiesUser: string;
  /** Empty means that the known one stays. */
  copiesPassword: string;
  copiesKeep: string;
  copiesSpeed: string;
}

const percent = (score: number | undefined): string => (score === undefined ? "" : String(Math.round(score * 100)));
/** Days for a form: "auto" is the same as nothing. */
export const daysText = (keep: Keep | null | undefined): string =>
  keep === undefined || keep === null || keep === "auto" ? "" : String(keep);

export function formOfGeneral({ values, defaults }: General): GeneralForm {
  const { storage = {}, detect = {}, search = {}, recognise = {}, describe = {}, alive = {}, mqtt = {}, copies = {} } = values;
  const text = (value: number | undefined, usual: number) => String(value ?? usual);
  return {
    keep: daysText(storage.keep_days),
    motion: daysText(storage.keep_motion_days),
    events: daysText(storage.keep_events_days),
    before: text(storage.before_event_s, defaults.storage.before_event_s),
    after: text(storage.after_event_s, defaults.storage.after_event_s),
    free: text(storage.min_free_gb, defaults.storage.min_free_gb),
    most: storage.max_gb === undefined ? "" : String(storage.max_gb),
    backup: storage.backup ?? defaults.storage.backup,
    detect: detect.enabled ?? defaults.detect.enabled,
    objects: detect.objects ?? defaults.detect.objects,
    sure: percent(detect.min_score),
    sures: Object.fromEntries(Object.entries(detect.min_scores ?? {}).map(([o, s]) => [o, percent(s)])),
    fps: text(detect.fps, defaults.detect.fps),
    threshold: text(detect.motion_threshold, defaults.detect.motion_threshold),
    size: String(Math.round((detect.min_size ?? defaults.detect.min_size) * 1000) / 10),
    known: text(detect.keep_days, defaults.detect.keep_days),
    search: search.enabled ?? true,
    plates: recognise.plates ?? false,
    faces: recognise.faces ?? false,
    pets: recognise.pets ?? false,
    describe: (describe.enabled ?? true) && Boolean(describe.server),
    server: describe.server ?? "",
    model: describe.model ?? "",
    alive: (alive.enabled ?? true) && Boolean(alive.host),
    aliveUrl: "",
    mqtt: (mqtt.enabled ?? true) && Boolean(mqtt.server),
    broker: mqtt.server ?? "",
    mqttUser: mqtt.username ?? "",
    mqttPassword: "",
    mqttEncrypted: mqtt.encrypted ?? false,
    mqttCertificate: mqtt.certificate ?? "",
    topic: mqtt.topic ?? defaults.mqtt.topic,
    discovery: mqtt.discovery ?? true,
    copies: (copies.enabled ?? true) && Boolean(copies.url),
    copiesUrl: copies.url ?? "",
    copiesUser: copies.username ?? "",
    copiesPassword: "",
    copiesKeep: text(copies.keep_days, defaults.copies.keep_days),
    copiesSpeed: text(copies.max_mbit, defaults.copies.max_mbit),
  };
}

/** A number as people write it, also with a comma. */
export const read = (text: string): number => (text.trim() === "" ? NaN : Number(text.trim().replace(",", ".")));

/** Why this cannot be saved, or nothing. */
export function wrongIn(form: GeneralForm, general?: General): string | undefined {
  const amounts: [string, string, number, number, boolean][] = [
    ["The days for recordings", form.keep, 0, 36500, true],
    ["The days for motion", form.motion, 0.01, 36500, true],
    ["The days for events", form.events, 0.01, 36500, true],
    ["The seconds before an event", form.before, 0, 600, false],
    ["The seconds after an event", form.after, 0, 600, false],
    ["The free space", form.free, 0.1, 1e6, false],
    ["The space for recordings", form.most, 0.1, 1e6, true],
    ["The pictures per second", form.fps, 0.5, 30, false],
    ["The change that counts as motion", form.threshold, 2, 200, false],
    ["The smallest size", form.size, 0, 90, false],
    ["The days in the list of events", form.known, 0.01, 36500, false],
    ["The days for copies", form.copiesKeep, 0.01, 36500, false],
    ["The speed for copies", form.copiesSpeed, 0.1, 10000, false],
  ];
  for (const [name, text, least, most, optional] of amounts) {
    if (optional && text.trim() === "") continue;
    const value = read(text);
    if (!(value >= least && value <= most)) return `${name} must be a number from ${least} to ${most}.`;
  }
  if (form.detect && !form.objects.length) return "Choose at least one thing to look for, or turn detection off.";
  if (form.describe && !form.server.trim()) return "Enter the address of the language model, or turn descriptions off.";
  if (form.alive && !form.aliveUrl.trim() && !general?.values.alive?.host) return "Enter the address for the sign of life, or turn it off.";
  if (form.mqtt && !form.broker.trim()) return "Enter the address of the MQTT broker, or turn MQTT off.";
  if (form.copies && !form.copiesUrl.trim()) return "Enter the address for the copies, or turn them off.";
  return undefined;
}

/** Only what differs. What equals the default is removed, so that a better default can come later. */
export function patchOfGeneral(form: GeneralForm, general: General): Patch {
  const before = formOfGeneral(general);
  const { defaults } = general;
  const patch: Record<string, Record<string, unknown>> = {};
  const set = <K extends keyof GeneralForm>(section: string, key: string, field: K, value: (v: GeneralForm[K]) => unknown) => {
    if (JSON.stringify(form[field]) === JSON.stringify(before[field])) return;
    (patch[section] ??= {})[key] = value(form[field]);
  };
  const amount = (usual?: number | null) => (text: string) => {
    const value = read(text);
    return Number.isNaN(value) || value === usual ? null : value;
  };
  const score = (text: string) => (text === "" ? null : Number(text) / 100);
  set("storage", "keep_days", "keep", amount());
  set("storage", "keep_motion_days", "motion", amount());
  set("storage", "keep_events_days", "events", amount());
  set("storage", "before_event_s", "before", amount(defaults.storage.before_event_s));
  set("storage", "after_event_s", "after", amount(defaults.storage.after_event_s));
  set("storage", "min_free_gb", "free", amount(defaults.storage.min_free_gb));
  set("storage", "max_gb", "most", amount());
  set("storage", "backup", "backup", (on) => on);
  set("detect", "enabled", "detect", (on) => on);
  set("detect", "objects", "objects", (list) => list);
  set("detect", "min_score", "sure", score);
  set("detect", "min_scores", "sures", (sures) => {
    const all = new Set([...Object.keys(before.sures), ...Object.keys(sures)]) as Set<ObjectName>;
    return Object.fromEntries([...all].map((o) => [o, score(sures[o] ?? "")]));
  });
  set("detect", "fps", "fps", amount(defaults.detect.fps));
  set("detect", "motion_threshold", "threshold", amount(defaults.detect.motion_threshold));
  set("detect", "min_size", "size", (text) => (read(text) ? read(text) / 100 : null));
  set("detect", "keep_days", "known", amount(defaults.detect.keep_days));
  set("search", "enabled", "search", (on) => on);
  set("recognise", "plates", "plates", (on) => on || null);
  set("recognise", "faces", "faces", (on) => on || null);
  set("recognise", "pets", "pets", (on) => on || null);
  set("describe", "enabled", "describe", (on) => on);
  const text = (value: string) => value.trim() || null;
  set("describe", "server", "server", text);
  set("describe", "model", "model", text);
  set("alive", "enabled", "alive", (on) => on);
  set("alive", "url", "aliveUrl", text);
  set("mqtt", "enabled", "mqtt", (on) => on);
  set("mqtt", "server", "broker", text);
  set("mqtt", "username", "mqttUser", text);
  set("mqtt", "password", "mqttPassword", text);
  set("mqtt", "encrypted", "mqttEncrypted", (on) => on || null);
  // Its field is not to be seen then, and nobody could take back what is wrong in it.
  if (form.mqttEncrypted) set("mqtt", "certificate", "mqttCertificate", text);
  else if (before.mqttCertificate) (patch.mqtt ??= {}).certificate = null;
  set("mqtt", "topic", "topic", (t) => (t.trim() === defaults.mqtt.topic ? null : text(t)));
  set("mqtt", "discovery", "discovery", (on) => on);
  set("copies", "enabled", "copies", (on) => on);
  set("copies", "url", "copiesUrl", text);
  set("copies", "username", "copiesUser", text);
  set("copies", "password", "copiesPassword", text);
  set("copies", "keep_days", "copiesKeep", amount(defaults.copies.keep_days));
  set("copies", "max_mbit", "copiesSpeed", amount(defaults.copies.max_mbit));
  // Without a name there is no password either.
  for (const section of [patch.mqtt, patch.copies]) {
    if (section && "username" in section && !section.username) section.password = null;
  }
  return patch;
}

/** How it goes with the copies, in words. */
export function copied({ time_ms, error, works, bytes, oldest_ms }: Copies, now: number): string {
  const there = oldest_ms === null ? "" : ` ${size(bytes)} are there, the oldest recorded ${when(oldest_ms, now)}.`;
  if (error) return `Not copied at the moment: ${error}. What is missing will follow, as long as it is still recorded here.${there}`;
  if (!works) return "Trying the address …";
  if (oldest_ms === null) return "It works. The first copy follows after the next event.";
  return `${time_ms === null ? "It works." : `It works. The last copied recording ended ${when(time_ms, now)}.`}${there}`;
}

const about = (text: string): string => (read(text) === 1 ? "1 day" : `${text.trim()} days`);

/** In words, what a choice of days means. */
export function meaning(form: Pick<GeneralForm, "keep" | "motion" | "events">): string {
  const all = form.keep.trim() === "" ? Infinity : read(form.keep);
  const longer = (
    [
      ["events", form.events],
      ["motion", form.motion],
    ] as const
  ).filter(([, days]) => days.trim() !== "" && (all === Infinity || read(days) > all));
  const first =
    all === Infinity
      ? "Everything stays as long as there is space. When the disk is full, the oldest recordings are overwritten."
      : all === 0
        ? "Recordings without anything in them are deleted after ten minutes."
        : `Everything stays for ${about(form.keep)}, less if the disk is full.`;
  const rest = longer.map(([what, days]) =>
    all === Infinity
      ? `Those with ${what} are overwritten last, for ${about(days)}.`
      : `Those with ${what} stay for ${about(days)}.`,
  );
  return [first, ...rest].join(" ");
}

/** In a sentence, how the copy beside the recordings is. */
export function backedUp({ time_ms, error, same_disk }: Backup, now: number): string {
  const last = time_ms === null ? "" : `Last copied ${when(time_ms, now)}.`;
  if (error) return `This does not work: ${error}. ${last}`.trim();
  if (same_disk) return `${last} It is on the same disk as the rest, so it does not help if that breaks.`.trim();
  return last || "The first copy is being made.";
}
