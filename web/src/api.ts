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
  codec: string;
  width: number;
  height: number;
  lost_packets: number;
}

export interface Overview {
  now_ms: number;
  recorder: { running: boolean; free_bytes: number; error: string | null };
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

export async function getRanges(camera: string, from: number, to: number): Promise<Range[]> {
  const response = await request(`/api/cameras/${camera}/recordings?from=${from}&to=${to}`);
  return (await response.json()).ranges;
}

export const playlistUrl = (camera: string, from: number, to: number): string =>
  `/api/cameras/${camera}/playlist.m3u8?from=${Math.floor(from)}&to=${Math.floor(to)}`;
