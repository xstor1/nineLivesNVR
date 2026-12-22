import type { Range } from "./time.ts";

export interface Session {
  app: string;
  login_required: boolean;
  user: string | null;
}

export interface Camera {
  name: string;
  title: string;
  state: "connecting" | "recording" | "waiting";
  error: string | null;
  last_frame_ms: number | null;
  /** Start of the oldest and end of the newest recording. */
  oldest_ms: number | null;
  newest_ms: number | null;
  width: number;
  height: number;
}

export interface Overview {
  now_ms: number;
  recorder: { running: boolean; seen_ms: number; free_bytes: number; error: string | null };
  cameras: Camera[];
}

export class HttpError extends Error {
  status: number;
  constructor(status: number) {
    super(`HTTP ${status}`);
    this.status = status;
  }
}

async function request(path: string, init?: RequestInit): Promise<Response> {
  const response = await fetch(path, { signal: AbortSignal.timeout(15_000), ...init });
  if (!response.ok) throw new HttpError(response.status);
  return response;
}

export const getSession = async (): Promise<Session> => (await request("/api/session")).json();
export const getOverview = async (): Promise<Overview> => (await request("/api/cameras")).json();

export async function logIn(name: string, password: string): Promise<void> {
  await request("/api/login", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ name, password }),
  });
}

export async function logOut(): Promise<void> {
  await request("/api/logout", { method: "POST" });
}

/** Players report fractions of a millisecond, the server takes whole ones. */
const period = (from: number, to: number) => `from=${Math.floor(from)}&to=${Math.ceil(to)}`;

export async function getRanges(camera: string, from: number, to: number): Promise<Range[]> {
  const response = await request(rangesUrl(camera, from, to));
  return (await response.json()).ranges;
}

export const rangesUrl = (camera: string, from: number, to: number): string =>
  `/api/cameras/${camera}/recordings?${period(from, to)}`;

export const playlistUrl = (camera: string, from: number, to: number): string =>
  `/api/cameras/${camera}/playlist.m3u8?${period(from, to)}`;
