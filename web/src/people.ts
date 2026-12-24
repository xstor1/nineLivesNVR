/** Names for faces and number plates. */

import { type Found, getEvents, HttpError } from "./api.ts";

export interface Person {
  id: number;
  name: string;
  /** Numbers of the pictures. */
  pictures: number[];
}
export interface KnownPlate {
  text: string;
  name: string;
}
export interface Known {
  people: Person[];
  plates: KnownPlate[];
  /** Pictures on which no face was found. */
  faceless: number[];
  /** Why nothing is recognised. */
  error: string | null;
}

async function send(method: string, path: string, body?: unknown): Promise<Response> {
  const picture = body instanceof Blob;
  const response = await fetch(`/api/${path}`, {
    method,
    signal: AbortSignal.timeout(20_000),
    ...(body === undefined
      ? {}
      : { headers: { "Content-Type": picture ? "image/jpeg" : "application/json" }, body: picture ? body : JSON.stringify(body) }),
  });
  if (!response.ok) throw new HttpError(response.status);
  return response;
}

export const getKnown = async (): Promise<Known> => (await send("GET", "people")).json();
export const addPerson = async (name: string): Promise<number> => (await (await send("POST", "people", { name })).json()).id;
export const renamePerson = (id: number, name: string) => send("PATCH", `people/${id}`, { name });
export const removePerson = (id: number) => send("DELETE", `people/${id}`);
export const addFace = (id: number, event: number) => send("POST", `people/${id}/face`, { event });
/** The face is of no use. It is not looked for again in this event. */
export const refuseFace = (event: number) => send("DELETE", `events/${event}/face.jpg`);
export const addPicture = (id: number, picture: Blob) => send("POST", `people/${id}/picture`, picture);
export const removePicture = (id: number) => send("DELETE", `faces/${id}`);
export const namePlate = (text: string, name: string) => send("PUT", `plates/${encodeURIComponent(text)}`, { name });
export const forgetPlate = (text: string) => send("DELETE", `plates/${encodeURIComponent(text)}`);

export const pictureUrl = (id: number): string => `/api/faces/${id}`;
export const faceUrl = (event: number): string => `/api/events/${event}/face.jpg`;
export const plateUrl = (event: number): string => `/api/events/${event}/plate.jpg`;

/** Events with a clear face nobody has a name for, or with any number plate. */
export const strangers = async (limit: number): Promise<Found[]> => (await getEvents("person=clear", { limit })).events;
export const withPlates = async (limit: number): Promise<Found[]> => (await getEvents("plate=*", { limit })).events;

/** Without those that have just got a name or were deleted: it takes the server a moment to go through all faces. */
export const nameless = (faces: Found[], done: ReadonlySet<number>): Found[] =>
  faces.filter((e) => e.recognised.face && !done.has(e.id));

/** What went wrong, in words. */
export const reason = (e: unknown): string =>
  e instanceof HttpError && e.status === 409
    ? "Somebody has this name already."
    : e instanceof HttpError && e.status === 404
      ? "This does not exist any more."
      : "This did not work. Try again.";

/** As plates are compared: O and 0, I and 1 look the same on many of them. */
export const plainPlate = (text: string): string =>
  text.toUpperCase().replace(/[^A-Z0-9]/g, "").replaceAll("O", "0").replaceAll("I", "1");

export interface PlateSeen {
  text: string;
  name: string | null;
  /** The newest event. */
  last: Found;
  count: number;
}

/** Each plate once, the newest first. */
export function platesOf(events: Found[]): PlateSeen[] {
  const all = new Map<string, PlateSeen>();
  for (const e of events) {
    const { plate, plate_name: name } = e.recognised;
    if (!plate) continue;
    const seen = all.get(plainPlate(plate));
    if (seen) seen.count += 1;
    else all.set(plainPlate(plate), { text: plate, name, last: e, count: 1 });
  }
  return [...all.values()];
}

/** A person with this name, however it is written. */
export const called = (people: Person[], name: string): Person | undefined =>
  people.find((p) => p.name.toLowerCase() === name.trim().replace(/\s+/g, " ").toLowerCase());

/** Photographs of phones are much larger than a face needs. */
const LONGEST = 1600;
export async function smaller(file: Blob): Promise<Blob> {
  const image = await createImageBitmap(file);
  const scale = Math.min(1, LONGEST / Math.max(image.width, image.height));
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(image.width * scale));
  canvas.height = Math.max(1, Math.round(image.height * scale));
  canvas.getContext("2d")?.drawImage(image, 0, 0, canvas.width, canvas.height);
  image.close();
  return new Promise((done, failed) =>
    canvas.toBlob((blob) => (blob ? done(blob) : failed(new Error("no picture"))), "image/jpeg", 0.92),
  );
}
