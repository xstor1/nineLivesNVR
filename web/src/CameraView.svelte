<script lang="ts">
  import { untrack } from "svelte";
  import { acceptView, getBookmarks, getEvent, getEvents, getMarks, getMotion, getNewer, getRanges, getRecorded, type Camera, type Found, type Mark, type Overview, type Page, type Recorded } from "./api.ts";
  import AreaPicker from "./AreaPicker.svelte";
  import BookmarkBox from "./BookmarkBox.svelte";
  import { allBookmarks, type Bookmark, titleOf } from "./bookmarks.ts";
  import Cat from "./Cat.svelte";
  import {
    choiceAddress,
    choiceQuery,
    hasRecording,
    isDoubtful,
    isRanked,
    LEAD,
    length,
    markNear,
    markTitle,
    nameOf,
    OBJECTS,
    parseChoice,
    similarLink,
    speedText,
  } from "./events.ts";
  import Glimpse from "./Glimpse.svelte";
  import Header from "./Header.svelte";
  import Icon from "./Icon.svelte";
  import { around as aroundFeet, never } from "./areas.ts";
  import { ignoreThere } from "./ignore.ts";
  import { sentence } from "./setup.ts";
  import { keptList } from "./listed.svelte.ts";
  import type { LiveState } from "./live.ts";
  import LiveVideo from "./LiveVideo.svelte";
  import Moment from "./Moment.svelte";
  import PartResults from "./PartResults.svelte";
  import { motionText, nextMotion, type Part, REACH, reach } from "./motion.ts";
  import { time } from "./now.svelte.ts";
  import { numberKeys } from "./numbers.ts";
  import Picture from "./Picture.svelte";
  import Player from "./Player.svelte";
  import SaveBar from "./SaveBar.svelte";
  import { around, aroundEvent, fitting, type Grip, moveEnd, moveStart } from "./save.ts";
  import { keepSpot, spotName } from "./spot.ts";
  import { isOffline, lastSeen, offlineSince, present, summary, trouble, unusual } from "./status.ts";
  import TimeBar from "./TimeBar.svelte";
  import {
    clock,
    DAY,
    fromDay,
    HOUR,
    MINUTE,
    moment,
    nearestRecorded,
    type Range,
    recordedAt,
    SECOND,
    view,
    when,
  } from "./time.ts";
  import TimePanel from "./TimePanel.svelte";
  import { beside, togetherLink } from "./together.ts";
  import Turning from "./Turning.svelte";
  import { isWhole, toggleAt, WHOLE, zoomAt, zoomText } from "./zoom.ts";
  import Zoomed from "./Zoomed.svelte";

  interface Props {
    overview: Overview;
    camera: Camera;
    /** The moment in the address; live without it. */
    start?: number;
    /** The rest of the address: the event and the filters of the list it was opened from. */
    context: string;
    /** The page that led here. */
    origin: string;
    /** This person may change nothing. */
    watches: boolean;
  }
  let { overview, camera, start, context, origin, watches }: Props = $props();

  let ignoring = $state(false);
  let ignored = $state.raw<{ id: number; said: string }>();
  async function ignoreIt(event: Found) {
    const { id, object, area } = event;
    if (!area || ignoring) return;
    ignoring = true;
    try {
      await ignoreThere(event.camera, aroundFeet({ object, area }, camera.detect?.objects ?? []));
      ignored = { id, said: "Saved. It can be changed in Zones." };
    } catch (e) {
      ignored = { id, said: sentence(e) };
    }
    ignoring = false;
  }

  const SPANS = [
    ["10 min", 10 * MINUTE],
    ["1 hour", HOUR],
    ["6 hours", 6 * HOUR],
    ["Day", DAY],
  ] as const;
  const SPEEDS = [0.25, 0.5, 1, 2, 4, 8];
  /** Closer to the present than this, live video is shown instead. */
  const LIVE_MS = 4 * SECOND;

  const name = $derived(camera.name);
  const now = $derived(time.now);
  const offline = $derived(isOffline(camera));
  const health = $derived(summary(overview));

  // svelte-ignore state_referenced_locally
  let target = $state.raw(start === undefined ? undefined : { ms: start });
  let current = $state<number>();
  let preview = $state<number>();
  /** Moment of the picture that is shown while the bar moves, and until the video is there. */
  let glimpsed = $state<number>();
  let playing = $state(true);
  let speed = $state(1);
  let span = $state<number>(HOUR);
  let panel = $state(false);
  /** The part of the recording to be saved. */
  let chosen = $state.raw<Range>();
  /** The middle of the time bar while a part is chosen, and its length from before. */
  let centre = $state<number>();
  let usual: number | undefined;
  /** The end that is being dragged. */
  let trimming = $state<number>();
  /** The chosen part is played again and again. */
  let repeat = $state(false);
  let ranges = $state.raw<Range[]>([]);
  let damaged = $state.raw<Range[]>([]);
  let known = $state.raw<{ camera: string; range: Range }>();
  /** The small picture is often squeezed. */
  const shape = $derived(camera.height ? camera.width / camera.height : undefined);
  let marked = $state.raw<{ camera: string; marks: Mark[] }>();
  const marks = $derived(marked?.camera === name ? marked.marks : []);
  let note = $state<{ text: string; to?: number; label?: string }>();
  let small = $state<LiveState>("loading");
  /** The end of the recording when the camera was opened, shown until live video comes. */
  const before = $derived.by(() => {
    void [name, live];
    const newest = untrack(() => camera.newest_ms);
    return newest === null ? undefined : newest - 1;
  });
  let smallShown = $state(false);
  let full = $state<LiveState>("loading");
  let fullShown = $state(false);
  // What one camera cannot do says nothing about the next one.
  $effect.pre(() => {
    void name;
    full = "loading";
    fullShown = false;
  });
  let strip = $state<HTMLElement>();
  // On a phone the cameras are in a row, and the open one may be outside of it.
  $effect(() => {
    void name;
    const link = strip?.querySelector<HTMLElement>("[aria-current=true]");
    if (strip && link) strip.scrollLeft = link.offsetLeft - (strip.clientWidth - link.offsetWidth) / 2;
  });
  const back = $derived(
    origin.startsWith("#events") ? "Back to events" : origin.startsWith("#activity") ? "Back to activity" : origin.startsWith("#bookmarks") ? "Back to bookmarks" : "Back to all cameras",
  );
  let player = $state<Player>();
  let box = $state<HTMLElement>();
  /** The buttons that turn the camera are shown. */
  let turning = $state(false);
  let fullscreen = $state(false);
  /** The part of the picture that is seen. It stays while the time changes, not on another camera. */
  let zoom = $state.raw(WHOLE);
  $effect.pre(() => {
    void name;
    zoom = WHOLE;
  });
  /** Somebody listens. Browsers want a click before they make a sound, so it is never on by itself. */
  let listening = $state(false);
  const sound = $derived(listening && camera.sound);

  let trimmed = false;
  $effect(() => {
    const wanted = trimming ?? preview;
    if (wanted !== undefined) {
      trimmed = trimming !== undefined;
      return void (glimpsed = wanted);
    }
    // The video may begin elsewhere or not at all. After trimming it did not move.
    const timer = setTimeout(() => (glimpsed = undefined), trimmed ? 600 : 3000);
    return () => clearTimeout(timer);
  });
  const inside = (ms: number | undefined) => ms !== undefined && ms >= range[0] && ms < range[1];
  function played(ms: number) {
    // The bar stands still while a part is chosen, unless the moment leaves it.
    if (centre !== undefined && inside(current) && !inside(ms)) centre = ms;
    current = ms;
    if (repeat && chosen) {
      // Farther away somebody went elsewhere on purpose.
      if (ms > chosen[1] + 5 * SECOND || ms < chosen[0] - 10 * SECOND) repeat = false;
      else if (ms >= chosen[1]) again();
    }
    if (preview === undefined && glimpsed !== undefined && Math.abs(ms - glimpsed) < 10 * SECOND) glimpsed = undefined;
  }

  const warned = $derived(health.bad && overview.recorder.running && health.camera !== camera);
  const live = $derived(target === undefined);
  /** Since when it seems to be covered or turned. */
  const odd = $derived(unusual([camera])[0]?.detect?.unusual_ms ?? undefined);
  let accepted = $state<{ camera: string; since?: number; problem?: string }>();
  const told = $derived(odd !== undefined && (accepted?.camera !== name || accepted.since !== odd));
  async function isRight() {
    const [camera, since] = [name, odd];
    accepted = await acceptView(camera).then(
      () => ({ camera, since }),
      (e: unknown) => ({ camera, problem: sentence(e) }),
    );
  }
  /** No live video has come yet. */
  const connecting = $derived(live && !offline && !smallShown && !fullShown);
  // Without a picture the last moment that was seen is more useful than now.
  const at = $derived(target ? (current ?? target.ms) : offline ? (lastSeen(camera) ?? now) : now);
  const shown = $derived(preview ?? at);
  const range = $derived(live && span >= DAY ? view(now, span, true) : view(span >= DAY ? shown : (centre ?? shown), span));

  // The address decides, so that the back button and links work.
  $effect(() => {
    // Only the address counts. The target is set a moment before it.
    const now = untrack(() => target);
    if (start === undefined) target = undefined;
    else if (start !== now?.ms) {
      target = { ms: start };
      current = undefined;
    }
  });

  // Whole hours, so that playback does not ask again every second.
  const from = $derived(Math.floor(range[0] / HOUR) * HOUR - HOUR);
  const to = $derived(Math.ceil(range[1] / HOUR) * HOUR + HOUR);
  $effect(() => {
    const [camera, range]: [string, Range] = [name, [from, to]];
    let active = true;
    let last: { asked: number; result: Recorded } | undefined;
    const load = async () => {
      const asked = time.now;
      const asking = last ? getNewer(last.result, camera, last.asked, range) : getRecorded(camera, ...range);
      const result = await asking.catch(() => undefined);
      if (!active || !result) return;
      last = { asked, result };
      ({ ranges, damaged } = result);
      known = { camera, range };
    };
    // A finger on the bar passes many hours; only where it rests matters.
    const first = setTimeout(load, known?.camera === camera ? 150 : 0);
    const timer = setInterval(() => range[1] > time.now && !document.hidden && load(), 15_000);
    return () => {
      active = false;
      clearTimeout(first);
      clearInterval(timer);
    };
  });
  const detected = $derived(camera.detect !== null && Boolean(overview.analyzer?.seen_ms));
  $effect(() => {
    if (!detected) return void (marked = undefined);
    const [camera, a, b] = [name, from, to];
    let active = true;
    let failed = false;
    const load = async () => {
      const found = await getMarks(camera, a, b).catch(() => undefined);
      if (!active) return;
      failed = !found;
      if (found) marked = { camera, marks: found };
    };
    const first = setTimeout(load, 150);
    const timer = setInterval(() => (failed || b > time.now) && !document.hidden && load(), 10_000);
    return () => {
      active = false;
      clearTimeout(first);
      clearInterval(timer);
    };
  });

  let flagged = $state.raw<{ camera: string; list: Bookmark[] }>();
  const flags = $derived((flagged?.camera === name ? flagged.list : []).map((b) => ({ from: b.start_ms, to: b.end_ms, title: titleOf(b) })));
  /** The moment that is being marked. */
  let marking = $state<number>();
  /** Counts what was added here, so that it is seen at once. */
  let added = $state(0);
  $effect(() => {
    void added;
    const [camera, a, b] = [name, from, to];
    let active = true;
    const load = async () => {
      const list = await allBookmarks((to) => getBookmarks({ camera, from: a, to }), b).catch(() => undefined);
      if (active && list) flagged = { camera, list };
    };
    const first = setTimeout(load, 150);
    // A program may still report something that was before.
    const timer = setInterval(() => !document.hidden && load(), 10_000);
    return () => {
      active = false;
      clearTimeout(first);
      clearInterval(timer);
    };
  });

  /** Motion is searched in a part of the picture, which may still have to be drawn. */
  let picking = $state(false);
  let part = $state.raw<Part>();
  let motion = $state.raw<{ camera: string; part: Part; ranges: Range[]; since_ms: number | null }>();
  const moved = $derived(motion && motion.camera === name && motion.part === part ? motion : undefined);
  $effect.pre(() => {
    void name;
    endSearch();
  });
  function endSearch() {
    picking = false;
    part = undefined;
  }
  let partBox = $state<HTMLElement>();
  function drawPart() {
    zoom = WHOLE;
    picking = true;
    turning = false;
    // On a phone, the button is far below the picture.
    if ((box?.getBoundingClientRect().top ?? 0) < 0) window.scrollTo({ top: 0, behavior: "smooth" });
  }
  const toggleSearch = () => (picking || part ? endSearch() : drawPart());
  $effect(() => {
    const [camera, wanted, a, b] = [name, part, from, to];
    if (!wanted || !detected) return;
    let active = true;
    const load = async () => {
      const found = await getMotion(camera, wanted, [a, b]).catch(() => undefined);
      if (active && found) motion = { camera, part: wanted, ...found };
    };
    const first = setTimeout(load, motion?.part === wanted ? 150 : 0);
    const timer = setInterval(() => b > time.now && !document.hidden && load(), 10_000);
    return () => {
      active = false;
      clearTimeout(first);
      clearInterval(timer);
    };
  });
  async function stepMotion(direction: 1 | -1) {
    const [camera, wanted] = [name, part];
    if (!wanted || (live && direction > 0)) return;
    const id = ++stepping;
    const [a, b] = reach(at, direction, time.now);
    const found = b > a ? await getMotion(camera, wanted, [a, b]).catch(() => undefined) : { ranges: [] };
    if (id !== stepping || camera !== name || wanted !== part) return;
    if (!found) return say("The motion cannot be read right now. Try again in a moment.");
    const ms = nextMotion(found.ranges, at, direction);
    if (ms === undefined) return say(`Nothing moved there in the ${REACH / DAY} days ${direction > 0 ? "after" : "before"} this.`);
    playing = true;
    void play(ms - LEAD, { quiet: true });
  }

  /** What is on the bar: events, or motion while it is searched. */
  const bars = $derived<Mark[]>(
    part && detected ? (moved?.ranges ?? []).map(([from_ms, to_ms]) => ({ from_ms, to_ms, count: 1, objects: [], sure: true })) : marks,
  );
  /** A mark on the bar is a few points wide, so what is close to it means it. */
  function pick(ms: number) {
    const begin = markNear(bars, ms, span / 250);
    void play(begin === undefined ? ms : begin - LEAD, { quiet: begin !== undefined });
  }

  // The event that is being played, and where the next one comes from.
  const values = $derived(new URLSearchParams(context));
  const eventId = $derived(Number(values.get("event")) || undefined);
  const list = $derived.by(() => {
    const rest = new URLSearchParams(context);
    rest.delete("event");
    return rest.toString();
  });
  const choice = $derived(parseChoice(list));
  // Without a list, only what this camera has seen.
  const query = $derived(list ? choiceQuery(choice, now) : `camera=${name}`);
  let event = $state.raw<Found>();
  $effect(() => {
    const id = eventId;
    if (id === undefined) return void (event = undefined);
    if (untrack(() => event?.id) === id) return;
    event = undefined;
    getEvent(id).then(
      (found) => {
        if (eventId === id) event = found;
      },
      () => {},
    );
  });
  /** Results of a search have their own order, which only the list knows. */
  const results = $derived(isRanked(choice) ? keptList(query) : undefined);
  const steps = $derived(detected && (!isRanked(choice) || (results !== undefined && event !== undefined)));
  const recordedStill = (e: Found) =>
    hasRecording(e, overview.cameras.find((c) => c.name === e.camera)?.oldest_ms);

  let stepping = 0;
  async function step(direction: 1 | -1) {
    if (!steps || (live && direction > 0)) return;
    const id = ++stepping;
    let found: Found | undefined;
    if (results) {
      const all = [...new Map([...results.described, ...results.events].map((e) => [e.id, e])).values()];
      const here = all.findIndex((e) => e.id === event?.id);
      const rest = direction > 0 ? all.slice(here + 1) : all.slice(0, Math.max(here, 0)).reverse();
      found = rest.find(recordedStill);
    } else {
      const cursor = event
        ? `${event.start_ms}-${event.id}`
        : `${Math.floor(at) + LEAD}-${direction > 0 ? Number.MAX_SAFE_INTEGER : 0}`;
      // Events live longer than recordings, so many may have to be skipped.
      let next: string | null = cursor;
      for (let i = 0; i < 10 && next && !found; i++) {
        const more: { limit: number; after?: string; before?: string } = { limit: i ? 500 : 20, ...(direction > 0 ? { after: next } : { before: next }) };
        const page: Page | undefined = await getEvents(query, more).catch(() => undefined);
        if (id !== stepping) return;
        if (!page) return say("The events cannot be read right now. Try again in a moment.");
        found = page.events.find(recordedStill);
        next = page.next;
      }
    }
    if (!found) return say(direction > 0 ? "There is no later event with a recording." : "There is no earlier event with a recording.");
    event = found;
    playing = true;
    location.replace(addressOf(`${found.camera}/${Math.max(found.start_ms - LEAD, 0)}`, found.id));
  }
  /** What is on the screen, if it was not chosen from a list. */
  const seen = $derived(
    live
      ? present(camera) && `${present(camera)}, right now`
      : marks.filter((m) => m.from_ms <= shown && shown <= m.to_ms).map(markTitle)[0],
  );

  // What is being recorded right now is not in the last answer yet.
  const recorded = $derived.by((): Range[] => {
    if (known?.camera !== name) return [];
    const last = ranges.at(-1);
    if (!last || camera.state !== "recording" || now - last[1] > 40 * SECOND) return ranges;
    return [...ranges.slice(0, -1), [last[0], now]];
  });

  let noteTimer: ReturnType<typeof setTimeout> | undefined;
  function say(text: string, to?: number, label = `Back to ${moment(to ?? 0, now)}`) {
    clearTimeout(noteTimer);
    note = text || to !== undefined ? { text, to, label } : undefined;
    noteTimer = setTimeout(() => (note = undefined), 12_000);
  }

  /** Moments chosen one after another would only fill the back button. */
  function addressOf(to: string, event?: number) {
    const rest = [event && `event=${event}`, list].filter(Boolean).join("&");
    return `#camera/${to}${rest && `?${rest}`}`;
  }
  const address = (to: string, event?: number) => location.replace(addressOf(to, event));

  function goLive() {
    if (offline) return;
    playing = true;
    glimpsed = undefined;
    current = undefined;
    target = undefined;
    note = undefined;
    address(name);
  }

  let request = 0;
  async function play(wanted: number, { quiet = false, event }: { quiet?: boolean; event?: number } = {}) {
    panel = false;
    const id = ++request;
    const present = time.now;
    if (wanted > present - LIVE_MS && playing && !offline) return goLive();
    const before = target ? at : undefined;
    const camera = name;
    const found = await getRanges(camera, wanted - MINUTE, Math.min(wanted + DAY, present + MINUTE)).catch(
      () => undefined,
    );
    if (id !== request || camera !== name) return;
    if (!found) return say("The recorder does not answer. Try again in a moment.");
    let ms = nearestRecorded(found, wanted);
    const end = found.at(-1)?.[1];
    // The last seconds reach the disk with a small delay.
    if (ms === undefined && end !== undefined && wanted - end < 15 * SECOND) ms = Math.max(end - SECOND, 0);
    if (ms === undefined) {
      const newest = overview.cameras.find((c) => c.name === camera)?.newest_ms ?? undefined;
      const text = `Nothing was recorded ${when(wanted, present)} or in the day after it.`;
      if (newest === undefined || newest > wanted) return say(text);
      return say(text, newest - 30 * SECOND, "Watch the last recording");
    }
    ms = Math.floor(ms);
    const far = before !== undefined && Math.abs(ms - before) > MINUTE;
    const back = far && !quiet ? before : undefined;
    const skipped = ms - wanted > 2 * SECOND && !quiet;
    say(skipped ? `Nothing was recorded ${when(wanted, present)}. This is the next recording.` : "", back);
    current = ms;
    target = { ms };
    address(`${name}/${ms}`, event);
  }

  let missed = 0;
  /** A link or another camera may lead to a time without a recording. */
  function missing(ms: number) {
    // Asked once only: what the index knows may still be impossible to play.
    if (missed === ms) return;
    missed = ms;
    void play(ms, { event: eventId, quiet: eventId !== undefined });
  }

  function toggle() {
    if (live) {
      playing = offline;
      void play(offline ? at - 30 * SECOND : now - LIVE_MS, { quiet: true });
    } else {
      playing = !playing;
    }
  }

  /** The same moment on other cameras, too. Live video has a page of its own. */
  const others = $derived(togetherLink(beside(overview.cameras, camera), live ? now - 60 * SECOND : at));
  const followed = $derived(live ? "" : `/${Math.floor(at)}`);
  function choose(event: MouseEvent, to: string) {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.button !== 0) return;
    event.preventDefault();
    address(`${to}${followed}`);
  }

  /** Only false if that is certain. */
  function hasVideo([from, to]: Range): boolean {
    if (known?.camera !== name || from < known.range[0] || to > known.range[1]) return true;
    return recorded.some(([a, b]) => b > from && a < to);
  }
  function choosePart(part: Range) {
    chosen = part;
    span = fitting(
      part[1] - part[0],
      span,
      SPANS.map(([, length]) => length),
    );
    centre = (part[0] + part[1]) / 2;
  }
  function openSave() {
    if (chosen) return closeSave();
    usual = span;
    choosePart(event ? aroundEvent(event, now) : around(at, now));
  }
  function closeSave() {
    chosen = centre = trimming = undefined;
    repeat = false;
    span = usual ?? span;
  }
  /** What was seen at this moment, for saving all of it. */
  const whole = $derived.by((): Range | undefined => {
    if (!chosen) return undefined;
    const mark = marks.find((m) => m.from_ms - LEAD <= at && at <= m.to_ms + LEAD);
    return mark && aroundEvent({ start_ms: mark.from_ms, last_ms: mark.to_ms }, now);
  });
  function again() {
    if (!chosen) return;
    playing = true;
    if (!target) return void play(chosen[0], { quiet: true });
    current = chosen[0];
    target = { ms: chosen[0] };
  }
  function toggleRepeat() {
    repeat = !repeat;
    if (repeat) again();
  }
  /** With the part playing, a new beginning is shown at once. */
  function trimEnded(grip: Grip) {
    if (repeat && grip !== "end") again();
  }
  const ALL: Part = { x: 0, y: 0, w: 1, h: 1 };
  /** As large as the camera sends it, and never squeezed. */
  async function picture(of: Part = ALL, quality = 0.95, longest = Infinity): Promise<Blob | undefined> {
    const videos = [...(box?.querySelectorAll<HTMLVideoElement>(".screen video") ?? [])];
    const video = videos.findLast((v) => v.videoWidth > 0 && v.readyState >= 2);
    if (!video) return undefined;
    const canvas = document.createElement("canvas");
    const [w, h] = [video.videoWidth, video.videoHeight];
    const [width, height] = [(shape ? h * shape : w) * of.w, h * of.h];
    const scale = Math.min(longest / Math.max(width, height), 1);
    [canvas.width, canvas.height] = [Math.max(Math.round(width * scale), 1), Math.max(Math.round(height * scale), 1)];
    canvas.getContext("2d")?.drawImage(video, of.x * w, of.y * h, of.w * w, of.h * h, 0, 0, canvas.width, canvas.height);
    return new Promise((done) => canvas.toBlob((blob) => done(blob ?? undefined), "image/jpeg", quality));
  }
  /** Whatever is in the drawn part, on all cameras. Nobody has to have detected it. The model sees it small anyway. */
  async function findAlike() {
    const blob = part && (await picture(part, 0.9, 1024));
    if (!blob) return;
    const reader = new FileReader();
    reader.onload = () => {
      const spot = spotName(name, live ? now : at);
      keepSpot(spot, String(reader.result));
      location.hash = `#events${choiceAddress({ objects: [], cameras: [], spot })}`;
    };
    reader.readAsDataURL(blob);
  }

  function toggleFullscreen() {
    if (document.fullscreenElement) return void document.exitFullscreen();
    if (box?.requestFullscreen) return void box.requestFullscreen().catch(() => {});
    // iPhones can only enlarge the video itself.
    const video = box?.querySelector("video") as unknown as { webkitEnterFullscreen?: () => void } | null;
    video?.webkitEnterFullscreen?.();
  }

  const numbers = numberKeys(
    () => overview.cameras.length,
    (i) => address(`${overview.cameras[i]?.name}${followed}`),
  );

  function key(event: KeyboardEvent) {
    if (event.ctrlKey || event.metaKey || event.altKey || event.defaultPrevented) return;
    const element = event.target instanceof HTMLElement ? event.target : undefined;
    if (element?.closest("dialog")) return;
    if (event.key === "Escape") {
      if (panel) panel = false;
      else if (chosen) closeSave();
      else if (picking || part) endSearch();
      else if (!isWhole(zoom)) zoom = WHOLE;
      else if (!document.fullscreenElement) location.hash = origin;
      return;
    }
    if (element?.closest("input, select, dialog, [role=dialog]")) return;
    const press = event.key.toLowerCase();
    if (press === " " && !element?.closest("button, a")) toggle();
    else if (press === "arrowleft") void play(at - 10 * SECOND, { quiet: true });
    else if (press === "arrowright") void play(at + 10 * SECOND, { quiet: true });
    else if (press === "," && !live) player?.step(-1);
    else if (press === "." && !live) player?.step(1);
    else if (press === "p") void (part && detected ? stepMotion(-1) : step(-1));
    else if (press === "n") void (part && detected ? stepMotion(1) : step(1));
    else if (press === "b" && !watches && camera.newest_ms !== null) marking = at;
    else if (press === "a" && camera.newest_ms !== null) toggleSearch();
    else if (press === "z") zoom = toggleAt(zoom, [0.5, 0.5]);
    else if (press === "+" || press === "=") zoom = zoomAt(zoom, 1.4, [0.5, 0.5]);
    else if (press === "-") zoom = zoomAt(zoom, 1 / 1.4, [0.5, 0.5]);
    else if (press === "g") panel = true;
    else if (press === "l") goLive();
    else if (press === "f") toggleFullscreen();
    else if (press === "m" && camera.sound) listening = !listening;
    else if (press === "s" && camera.newest_ms !== null) openSave();
    else if ((press === "i" || press === "o") && camera.newest_ms !== null) {
      if (!chosen) openSave();
      if (chosen) chosen = press === "i" ? moveStart(chosen, at, now) : moveEnd(chosen, at);
    } else if (press === "e" && detected) location.hash = `events?camera=${name}`;
    else if (!numbers(press)) return;
    event.preventDefault();
  }
</script>

<svelte:window onkeydown={key} />
{#if marking !== undefined}
  <BookmarkBox camera={name} title={camera.title} at={marking} {now} onadded={() => (added += 1)} onclose={() => (marking = undefined)} />
{/if}
<svelte:document onfullscreenchange={() => (fullscreen = document.fullscreenElement === box)} />

{#snippet notice(inside: boolean)}
  {#if health.bad && overview.recorder.running}
    <a class={["notice", inside ? "inside" : "card"]} href={health.camera ? `#camera/${health.camera.name}` : "#"}>
      <Cat size={24} asleep />
      <span>
        <b>{health.title}</b>
        {#if health.camera && isOffline(health.camera) && lastSeen(health.camera)}since {moment(lastSeen(health.camera) ?? 0, now)}{/if}
      </span>
    </a>
  {/if}
{/snippet}

<Header title={camera.title} top={false}>
  {#snippet lead()}
    <a class="button icon" href={origin} aria-label={back} title={back}><Icon name="back" /></a>
  {/snippet}
  {#snippet detail()}
    {#if !live}Recording {fromDay(shown, now)}
    {:else if offline}<span class="red">{offlineSince(camera, now)}</span>, trying again by itself
    {:else}Live now{/if}
  {/snippet}
  {#snippet actions()}
    {#if detected}<a class="button desk" href="#events?camera={name}">Events</a>{/if}
    {#if overview.cameras.length > 1 && camera.newest_ms !== null}
      <a class="button icon desk" href={others} aria-label="Play with other cameras" title="Play with other cameras"><Icon name="together" /></a>
    {/if}
    {#if camera.sound}
      <button
        class="button icon"
        type="button"
        aria-label="Sound"
        title={listening ? "Switch the sound off" : "Listen"}
        aria-pressed={listening}
        onclick={() => (listening = !listening)}><Icon name={listening ? "loud" : "muted"} /></button
      >
    {/if}
    {#if camera.turns && !watches}
      <button
        class="button icon"
        type="button"
        aria-label="Turn the camera"
        title="Turn the camera"
        aria-pressed={turning && live}
        disabled={offline}
        onclick={() => {
          turning = !(turning && live);
          if (turning && !live) goLive();
        }}><Icon name="turn" /></button
      >
    {/if}
    <button
      class="button icon"
      type="button"
      aria-label="Save video or picture"
      title="Save video or picture"
      aria-pressed={chosen !== undefined}
      disabled={camera.newest_ms === null}
      onclick={openSave}><Icon name="save" /></button
    >
    {#if !watches && camera.newest_ms !== null}
      <button class="button icon desk" type="button" aria-label="Bookmark this moment" title="Bookmark this moment" onclick={() => (marking = at)}
        ><Icon name="bookmarks" /></button
      >
    {/if}
    {#if camera.newest_ms !== null}
      <button
        class="button icon desk"
        type="button"
        aria-label="Search a part of the picture"
        title="Search a part of the picture"
        aria-pressed={picking || part !== undefined}
        disabled={live && offline}
        onclick={toggleSearch}><Icon name="area" /></button
      >
    {/if}
    <button class="button icon" type="button" aria-label="Full screen" title="Full screen" onclick={toggleFullscreen}>
      <Icon name="full" />
    </button>
  {/snippet}
</Header>

{#if warned}{@render notice(false)}{/if}
{#if told}
  <div class="card notice odd" role="status">
    <span>
      <strong>This camera may be covered or turned.</strong>
      Its picture has been unlike all others since {moment(odd ?? 0, now)}.
      {#if accepted?.camera === name && accepted.problem}<span class="red">{accepted.problem}</span>{/if}
    </span>
    {#if !watches}<button class="button" type="button" title="From now on this counts as usual" onclick={isRight}>It is right like this</button>{/if}
  </div>
{/if}

<div class={["columns", { warned: warned || told, saves: chosen !== undefined }]}>
  <section class="card viewer" aria-label={camera.title} bind:this={box}>
    <div class={["screen", live && offline && "empty"]}>
      {#if live && offline}
        <div class="help">
          <Cat size={72} asleep />
          <h2>{lastSeen(camera) === null ? "No picture yet" : `No picture since ${moment(lastSeen(camera) ?? 0, now)}`}</h2>
          <ol>
            <li>Check that the camera has power.</li>
            <li>Check its network cable or Wi-Fi.</li>
            <li>Wait a minute. It reconnects by itself.</li>
            <li>Still offline? Call the person who set it up.</li>
          </ol>
          {#if camera.error}<p class="small mute">For them: {camera.error}</p>{/if}
          {#if camera.newest_ms !== null}
            <button class="button" type="button" onclick={toggle}>Watch the last recording</button>
          {/if}
        </div>
      {/if}
      {#if !(live && offline) || glimpsed !== undefined}
        <Zoomed bind:zoom>
          {#if target}
            <Player
              bind:this={player}
              bind:playing
              camera={name}
              {target}
              {speed}
              {sound}
              ontime={played}
              onend={(ms) => (repeat ? again() : play(ms + SECOND, { quiet: true }))}
              onmissing={missing}
            />
          {:else if !offline}
            {#key name}
              {#if !fullShown}
                <LiveVideo camera={name} contain ratio={shape} bind:shown={smallShown} bind:status={small} />
              {/if}
              {#if full !== "unsupported"}
                <LiveVideo camera={name} full contain {sound} ratio={shape} bind:shown={fullShown} bind:status={full} />
              {/if}
            {/key}
            <!-- Live video starts with a key frame, which some cameras send only every eight seconds. -->
            {#if connecting && before !== undefined && small !== "unsupported"}<Glimpse camera={name} at={before} />{/if}
          {/if}
          {#if glimpsed !== undefined}<Glimpse camera={name} at={glimpsed} />{/if}
          {#if part && !picking}<AreaPicker ratio={shape} {part} />{/if}
        </Zoomed>
        {#if picking}
          <AreaPicker
            ratio={shape}
            {part}
            onpick={(drawn) => {
              part = drawn;
              picking = false;
            }}
          />
        {/if}
      {/if}
      {#if connecting && glimpsed === undefined}
        <p class="message">
          <span>{small === "unsupported"
            ? "This browser cannot show the picture of this camera. Try another one, such as Safari or Edge."
            : small === "unavailable"
              ? "No live picture. Trying again."
              : "Connecting…"}{#if before !== undefined && small !== "unsupported"}{" "}Last picture from {moment(before, now)}.{/if}</span>
        </p>
      {/if}
      {#if turning && live && !offline && camera.turns && !watches}{#key name}<Turning camera={name} />{/key}{/if}
      {#if !isWhole(zoom)}
        <button class="closer digits" type="button" title="Show the whole picture (Z)" onclick={() => (zoom = WHOLE)}>
          {zoomText(zoom)}<Icon name="close" size={16} />
        </button>
      {/if}
      {#if note}
        <div class="note" role="status">
          {#if note.text}<span>{note.text}</span>{/if}
          {#if note.to !== undefined}
            <button type="button" onclick={() => play(note?.to ?? now, { quiet: true })}>{note.label}</button>
          {/if}
        </div>
      {:else if !live && known?.camera === name && recordedAt(damaged, shown)}
        <div class="note" role="status"><span>Part of the video did not arrive from the camera</span></div>
      {/if}
    </div>
    {#if fullscreen}{@render notice(true)}{/if}

    {#if picking || part}
      <div class="about">
        <p role="status">
          {#if picking}
            <b>Draw over a part of the picture</b>
            <span class="mute small words">or tap one place, to see when something moved, came or went there</span>
          {:else}
            <b>{detected ? "Motion in this part" : "This part"}</b>
            <span class="mute small words"
              >{!detected
                ? "Motion is known only for cameras with detection"
                : moved
                  ? motionText(moved.ranges, range, moved.since_ms, now)
                  : "Searching…"}</span
            >
          {/if}
        </p>
        {#if !picking}
          <button class="button desk" type="button" onclick={drawPart}>Draw again</button>
          {#if overview.analyzer?.search}
            <button class="button desk" type="button" aria-label="Find what looks like this" title="Find what looks like this, on all cameras" onclick={findAlike}
              ><Icon name="similar" size={18} />Find similar</button
            >
          {/if}
          {#if detected}
            <button class="button" type="button" aria-label="Previous motion" onclick={() => stepMotion(-1)}><Icon name="back" size={18} /></button>
            <button class="button" type="button" aria-label="Next motion" disabled={live} onclick={() => stepMotion(1)}
              ><Icon name="next" size={18} /></button
            >
          {/if}
        {/if}
        <button class="button" type="button" aria-label="End the search" title="End the search" onclick={endSearch}><Icon name="close" size={18} /></button>
      </div>
      {#if !picking}
        <div class="next">
          <button class="button" type="button" onclick={() => partBox?.scrollIntoView({ behavior: "smooth", block: "start" })}>Show pictures</button>
          {#if overview.analyzer?.search}<button class="button" type="button" onclick={findAlike}>Find similar</button>{/if}
        </div>
      {/if}
    {:else if detected}
      <div class="about">
        <p>
          {#if event}
            <b>{nameOf(event)}</b>
            <span class="mute digits"
              >{moment(event.start_ms, now)}, {length(event.last_ms - event.start_ms)}{event.zones.length
                ? `, ${[...new Set(event.zones)].join(", ")}`
                : ""}{event.speed ? `, ${speedText(event)}` : ""}{event.recognised.plate ? `, ${event.recognised.plate}` : ""}</span
            >
            {#if event.description}<span class="small words" title={event.description.text}
                >{isDoubtful(event) ? `Probably not a ${OBJECTS[event.object][0].toLowerCase()}. ` : ""}{event.description.text}</span
              >{/if}
          {:else if seen}<b>{seen}</b>
          {:else}<span class="mute">{live ? "Nothing in view right now" : "No event at this moment"}</span>{/if}
        </p>
        {#if event && isDoubtful(event) && event.area && event.object !== "person" && !watches}
          {#if ignored?.id === event.id}
            <span class="small mute wrong" role="status">{ignored.said}</span>
          {:else}
            {const wrong = $derived(event)}
            <button class="button wrong" type="button" disabled={ignoring} title="Everything else is still looked for there" onclick={() => ignoreIt(wrong)}
              >{ignoring ? "Saving…" : never(wrong.object)}</button
            >
          {/if}
        {/if}
        {#if event && overview.analyzer?.search}
          <a class="button" href={similarLink(event)} aria-label="Similar events" title="Events that look like this one"
            ><Icon name="similar" size={18} /><span class="desk">Similar</span></a
          >
        {/if}
        {#if steps}
          <button class="button" type="button" aria-label="Previous event" onclick={() => step(-1)}
            ><Icon name="back" size={18} /><span class="desk">Previous event</span></button
          >
          <button class="button" type="button" aria-label="Next event" disabled={live} onclick={() => step(1)}
            ><span class="desk">Next event</span><Icon name="next" size={18} /></button
          >
        {/if}
      </div>
    {/if}
    <div class="controls">
      <div class="moves">
        <button class="button" type="button" aria-label="10 seconds back" onclick={() => play(at - 10 * SECOND, { quiet: true })}>−10 s</button>
        <button class="button main play" type="button" aria-label={playing && !(live && offline) ? "Pause" : "Play"} onclick={toggle}>
          <Icon name={playing && !(live && offline) ? "pause" : "play"} size={26} />
        </button>
        <button
          class="button"
          type="button"
          aria-label="10 seconds forward"
          disabled={live}
          onclick={() => play(at + 10 * SECOND, { quiet: true })}>+10 s</button
        >
      </div>
      <button
        class="button time digits"
        type="button"
        data-opens-time
        aria-label="Choose day and time, now {clock(shown)}"
        aria-expanded={panel}
        onclick={() => (panel = !panel)}
      >
        <span>{clock(shown, false)}<span class="mute">{clock(shown).slice(5)}</span></span>
        <Icon name="calendar" size={18} />
      </button>
      <select class="button speed" aria-label="Playback speed" title="Playback speed" bind:value={speed} disabled={live}>
        {#each SPEEDS as s (s)}<option value={s}>{s}×</option>{/each}
      </select>
      <button
        class={["button", "live", live && !offline && "main"]}
        type="button"
        aria-pressed={live && !offline}
        disabled={offline}
        onclick={goLive}
      >
        {live && !offline ? "Live" : "Go to live"}
      </button>
      {#if panel}
        <div class="panel">
          <TimePanel {at} {now} oldest={camera.oldest_ms} onpick={(ms) => play(ms)} onclose={() => (panel = false)} />
        </div>
      {/if}
      <div class="bar">
        <TimeBar
          camera={name}
          ratio={shape}
          {at}
          {now}
          bind:span
          {live}
          bind:preview
          ranges={recorded}
          damaged={known?.camera === name ? damaged : []}
          known={known?.camera === name && known.range[0] <= range[0] && known.range[1] >= range[1]}
          bind:chosen
          bind:centre
          bind:trimming
          ontrim={trimEnded}
          marks={bars.map((m) => ({ from: m.from_ms, to: m.to_ms, title: part ? "Motion" : markTitle(m) }))}
          {flags}
          onpick={pick}
        />
        {#if chosen}
          <div class="saving">
            <SaveBar
              camera={name}
              title={camera.title}
              {at}
              {now}
              bind:chosen
              recorded={hasVideo(chosen)}
              damaged={known?.camera === name ? damaged : []}
              {picture}
              {repeat}
              onrepeat={toggleRepeat}
              whole={whole && (whole[0] !== chosen[0] || whole[1] !== chosen[1]) ? whole : undefined}
              onwhole={choosePart}
              keeps={overview.exports && !watches}
              onclose={closeSave}
            />
          </div>
        {/if}
      </div>
      <div class="choice" role="group" aria-label="Length of the time bar">
        {#each SPANS as [title, length] (title)}
          <button
            type="button"
            aria-pressed={span === length}
            onclick={() => {
              span = length;
              if (chosen) centre = (chosen[0] + chosen[1]) / 2;
            }}>{title}</button
          >
        {/each}
      </div>
      <div class="more">
        {#if overview.cameras.length > 1 && camera.newest_ms !== null}<a class="button" href={others}>Side by side</a>{/if}
        {#if detected}
          <a class="button" href="#events?camera={name}">All events</a>
        {/if}
        {#if !watches && camera.newest_ms !== null}
          <button class="button" type="button" onclick={() => (marking = at)}>Bookmark</button>
        {/if}
        {#if camera.newest_ms !== null}
          <button class="button" type="button" aria-pressed={picking || part !== undefined} disabled={live && offline} onclick={toggleSearch}
            >Search a part</button
          >
        {/if}
      </div>
    </div>
  </section>

  {#if part && !picking}
    {#key part}
      <div class="results" bind:this={partBox}>
        <PartResults
        camera={name}
        {part}
        {range}
        {at}
        {now}
        {detected}
        motion={moved?.ranges}
        onplay={(ms) => {
          playing = true;
          void play(Math.max(ms, 0), { quiet: true });
          if ((box?.getBoundingClientRect().top ?? 0) < 0) window.scrollTo({ top: 0, behavior: "smooth" });
        }}
        />
      </div>
    {/key}
  {:else}
    <nav class="card" aria-label="Cameras" bind:this={strip}>
      <h2 class="small mute">{live ? "Live now" : `At ${moment(shown, now)}`}</h2>
      {#each overview.cameras as c, i (c.name)}
        <a href={addressOf(`${c.name}${followed}`)} aria-current={c.name === name} onclick={(e) => choose(e, c.name)}>
          <span class="thumb">{#if live}<Picture camera={c} count={overview.cameras.length} tiny />{:else}<Moment camera={c.name} at={shown} />{/if}</span>
          <span class="name">{c.title}{#if trouble(c, now)}<span class="small red">{isOffline(c) ? "Offline" : trouble(c, now)}</span>{/if}</span>
          <span class="small mute number" aria-hidden="true">{i + 1}</span>
        </a>
      {/each}
    </nav>
  {/if}
</div>

<style>
  .notice {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 44px;
    padding: 8px 14px;
    border-radius: 12px;
    --behind: var(--card);
  }
  .notice.inside {
    border-radius: 0;
    border-bottom: 1px solid var(--line);
  }
  .odd {
    justify-content: space-between;
  }
  .odd strong {
    font-weight: 500;
  }
  .odd button {
    flex: none;
  }
  .notice :global(svg),
  .notice b {
    color: var(--red);
  }
  .notice b {
    font-weight: 500;
  }
  .notice.card:hover {
    border-color: var(--edge);
  }
  .columns {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 340px;
    align-items: start;
    gap: 16px;
    /* Everything around the picture, so that the controls stay on the screen. */
    --rest: 394px;
  }
  .columns.warned {
    --rest: 458px;
  }
  /* The buttons for saving belong on the screen, too. */
  .columns.saves {
    --rest: 524px;
  }
  .columns.saves.warned {
    --rest: 588px;
  }
  .viewer {
    min-width: 0;
  }
  .screen {
    position: relative;
    height: min(calc((100vw - var(--side) - 420px) * 9 / 16), max(260px, 100dvh - var(--rest)));
    overflow: hidden;
    border-radius: 15px 15px 0 0;
    background: #18181a;
  }
  .screen.empty {
    height: auto;
    min-height: min(calc((100vw - var(--side) - 420px) * 9 / 16), max(260px, 100dvh - var(--rest)));
    display: grid;
    background: var(--fill);
  }
  .closer {
    position: absolute;
    top: 12px;
    right: 12px;
    display: flex;
    align-items: center;
    gap: 8px;
    height: 36px;
    padding: 0 10px 0 12px;
    border: 0;
    border-radius: 10px;
    background: rgb(17 17 19 / 0.78);
    color: #f2f2f3;
    font-weight: 500;
    cursor: pointer;
  }
  .message {
    position: absolute;
    inset: 0;
    pointer-events: none;
    display: grid;
    place-content: center;
    padding: 24px;
    color: #f2f2f3;
    text-align: center;
  }
  .message span {
    padding: 6px 12px;
    border-radius: 8px;
    background: rgb(24 24 26 / 0.8);
  }
  .help {
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 14px;
    padding: 24px;
    --behind: var(--fill);
  }
  ol {
    margin: 0;
    padding-left: 22px;
    line-height: 28px;
  }
  .note {
    position: absolute;
    bottom: 14px;
    left: 50%;
    display: flex;
    align-items: center;
    gap: 14px;
    width: max-content;
    max-width: calc(100% - 28px);
    min-height: 44px;
    padding: 6px 6px 6px 16px;
    border-radius: 12px;
    background: rgb(17 17 19 / 0.86);
    color: #f2f2f3;
    transform: translateX(-50%);
  }
  .note span {
    padding-right: 10px;
  }
  .note button {
    height: 36px;
    margin-left: -10px;
    padding: 0 12px;
    border: 1px solid #85858e;
    border-radius: 8px;
    background: none;
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
  }
  .note span + button {
    margin-left: 0;
  }
  .more {
    display: none;
  }
  .about {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 44px;
    padding: 12px 20px 0;
  }
  .about p {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    line-height: 20px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .about b {
    margin-right: 6px;
    font-weight: 500;
  }
  .about .button {
    grid-auto-flow: column;
    gap: 6px;
    padding: 0 12px;
  }
  .words {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .controls {
    position: relative;
    display: grid;
    grid-template: "moves time speed live" auto "bar bar bar bar" auto "spans spans spans spans" auto / 1fr auto 1fr auto;
    align-items: center;
    gap: 14px 8px;
    padding: 16px 20px 18px;
  }
  .moves {
    grid-area: moves;
    display: flex;
    gap: 8px;
  }
  .play {
    width: 60px;
    padding: 0;
  }
  .time {
    grid-area: time;
    grid-auto-flow: column;
    gap: 10px;
    font-size: 24px;
    font-weight: 600;
    letter-spacing: -0.015em;
  }
  .speed {
    grid-area: speed;
    justify-self: end;
    width: 84px;
    padding: 0 28px 0 12px;
  }
  .live {
    grid-area: live;
    min-width: 98px;
  }
  .panel {
    position: absolute;
    bottom: calc(100% - 8px);
    left: 50%;
    z-index: 4;
    width: 360px;
    transform: translateX(-50%);
  }
  .bar {
    grid-area: bar;
    min-width: 0;
  }
  .saving {
    margin-top: 14px;
  }
  .choice {
    grid-area: spans;
    justify-self: center;
  }
  nav {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 2px;
    max-height: calc(100dvh - 112px);
    padding: 8px;
    overflow-y: auto;
  }
  nav h2 {
    padding: 4px 8px 2px;
    font-weight: 400;
  }
  nav a {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px;
    border-radius: 12px;
  }
  nav a:hover,
  nav a[aria-current="true"] {
    background: var(--fill);
  }
  nav a[aria-current="true"] .name {
    font-weight: 500;
  }
  nav a[aria-current="true"] .thumb {
    --fill: var(--line);
  }
  .thumb {
    flex: none;
    width: 176px;
    aspect-ratio: 16 / 9;
    overflow: hidden;
    border-radius: 8px;
  }
  .name {
    flex: 1;
    min-width: 0;
    line-height: 1.35;
    overflow-wrap: anywhere;
  }
  .name .red {
    display: block;
  }
  .viewer:fullscreen {
    display: flex;
    flex-direction: column;
    border: 0;
    border-radius: 0;
  }
  .viewer:fullscreen .screen {
    flex: 1;
    height: auto;
    min-height: 0;
    border-radius: 0;
  }
  @media (max-width: 1300px) {
    .columns {
      grid-template-columns: minmax(0, 1fr);
    }
    .screen,
    .screen.empty {
      height: min(calc((100vw - var(--side) - 34px) * 9 / 16), max(200px, 100dvh - 300px));
    }
    .screen.empty {
      height: auto;
      min-height: 0;
    }
    nav {
      flex-direction: row;
      gap: 12px;
      margin: 0 -16px;
      padding: 2px 16px 8px;
      border: 0;
      border-radius: 0;
      background: none;
      overflow-x: auto;
    }
    nav h2,
    .number {
      display: none;
    }
    nav a {
      flex: none;
      flex-direction: column;
      align-items: stretch;
      gap: 7px;
      width: 196px;
    }
    .thumb {
      width: 180px;
    }
    .name {
      font-size: 13px;
    }
  }
  /* Beside the picture there is room for both. */
  .next {
    display: none;
  }
  .results {
    display: contents;
  }
  @media (max-width: 760px) {
    .next {
      display: grid;
      grid-auto-columns: 1fr;
      grid-auto-flow: column;
      gap: 8px;
      padding: 0 13px 12px;
    }
    .results {
      display: block;
    }
    .desk {
      display: none;
    }
    .more {
      grid-area: events;
      display: grid;
      grid-template-columns: 1fr 1fr;
      gap: 8px;
    }
    .about {
      flex-wrap: wrap;
      padding: 10px 14px 0;
    }
    /* Beside the other buttons it would push out what the event was. */
    .wrong {
      flex: 1 0 100%;
      order: 1;
    }
    .words {
      display: -webkit-box;
      white-space: normal;
      -webkit-box-orient: vertical;
      -webkit-line-clamp: 3;
      line-clamp: 3;
    }
    .controls {
      grid-template: "time live" auto "bar bar" auto "spans spans" auto "moves speed" auto "events events" auto / 1fr auto;
      padding: 14px 14px 16px;
    }
    .moves .button {
      padding: 0 10px;
    }
    .moves .play {
      width: 52px;
      padding: 0;
    }
    .time {
      justify-self: start;
    }
    .choice {
      justify-self: stretch;
    }
    .choice button {
      min-width: 0;
    }
    .panel {
      position: fixed;
      right: 12px;
      bottom: calc(var(--tabs) + 12px);
      left: 12px;
      width: auto;
      transform: none;
    }
    .note {
      padding-left: 12px;
      font-size: 13px;
    }
  }
</style>
