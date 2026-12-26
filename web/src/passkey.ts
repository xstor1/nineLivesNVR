/** Logging in with a finger, a face or the PIN of a device instead of the password (WebAuthn). */

import { HttpError, request } from "./api.ts";
import { sendTo } from "./setup.ts";

export interface Passkey {
  id: string;
  name: string;
  /** The name of the server for which it was made. It works for no other. */
  host: string;
  made_ms: number;
}
interface Keys {
  passkeys: Passkey[];
}
interface Offer {
  challenge: string;
  algorithms: number[];
  user: { id: string; name: string };
  known: string[];
}

export function toText(bytes: ArrayBuffer): string {
  const letters = Array.from(new Uint8Array(bytes), (b) => String.fromCharCode(b)).join("");
  return btoa(letters).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
}
export function toBytes(text: string): Uint8Array<ArrayBuffer> {
  return Uint8Array.from(atob(text.replaceAll("-", "+").replaceAll("_", "/")), (c) => c.charCodeAt(0));
}

/** Why this page cannot have passkeys, or nothing if it can. Browsers want HTTPS and a name. */
export function hindrance(place: { hostname: string; secure: boolean; known: boolean }): "address" | "browser" | undefined {
  const numbers = /^[\d.]+$|^\[/.test(place.hostname);
  if (!place.secure || numbers) return "address";
  return place.known ? undefined : "browser";
}
export const hindered = () =>
  hindrance({ hostname: location.hostname, secure: window.isSecureContext, known: typeof window.PublicKeyCredential === "function" });

/** A name to begin with. People have several devices and want to know later which one it was. */
export function deviceOf(agent: string): string {
  const all: [RegExp, string][] = [
    [/iPhone/, "iPhone"],
    [/iPad/, "iPad"],
    [/Android/, "Android phone"],
    [/Macintosh/, "Mac"],
    [/Windows/, "Windows computer"],
    [/CrOS/, "Chromebook"],
    [/Linux/, "Linux computer"],
  ];
  return all.find(([sign]) => sign.test(agent))?.[1] ?? "";
}

/** What went wrong in the browser. Whoever closes its window changed their mind, and that is no mistake. */
export function troubleOf(e: unknown): string {
  const name = e instanceof Error || e instanceof DOMException ? e.name : "";
  if (name === "NotAllowedError" || name === "AbortError") return "";
  if (name === "InvalidStateError") return "This device has a passkey for you already.";
  if (name === "SecurityError") return "The browser allows no passkeys at this address.";
  if (name === "NotSupportedError" || name === "ConstraintError") return "This device cannot make passkeys. It needs a screen lock.";
  return "This did not work. Try again.";
}

export const getPasskeys = () => sendTo<Keys>("GET", "/api/passkeys");
export const removePasskey = (id: string) => sendTo<Keys>("DELETE", `/api/passkeys/${encodeURIComponent(id)}`);
/** Also checks the password, before the device makes something that nobody could use. */
export const askForPasskey = (password: string) => sendTo<Offer>("POST", "/api/passkeys/new", { password });

/** Returns nothing if the window of the browser was closed. */
export async function makePasskey(offer: Offer, app: string, name: string): Promise<Keys> {
  const made = (await navigator.credentials.create({
    publicKey: {
      challenge: toBytes(offer.challenge),
      rp: { name: app },
      user: { id: toBytes(offer.user.id), name: offer.user.name, displayName: offer.user.name },
      pubKeyCredParams: offer.algorithms.map((alg) => ({ type: "public-key", alg })),
      excludeCredentials: offer.known.map((id) => ({ type: "public-key", id: toBytes(id) })),
      authenticatorSelection: { residentKey: "required", requireResidentKey: true, userVerification: "required" },
      attestation: "none",
      timeout: 240_000,
    },
  })) as PublicKeyCredential;
  const answer = made.response as AuthenticatorAttestationResponse;
  const key = answer.getPublicKey();
  if (!key) throw new Error("no key");
  return sendTo<Keys>("POST", "/api/passkeys", {
    name,
    id: toText(made.rawId),
    key: toText(key),
    algorithm: answer.getPublicKeyAlgorithm(),
    client: toText(answer.clientDataJSON),
    data: toText(answer.getAuthenticatorData()),
  });
}

/** Returns what to tell, or nothing after a login or if the window of the browser was closed. */
export async function logInWithPasskey(): Promise<{ inside: boolean; trouble: string }> {
  let challenge: string;
  try {
    ({ challenge } = (await (await request("/api/login/passkey")).json()) as { challenge: string });
  } catch {
    return { inside: false, trouble: NO_ANSWER };
  }
  let shown: PublicKeyCredential;
  try {
    shown = (await navigator.credentials.get({
      publicKey: { challenge: toBytes(challenge), userVerification: "required", timeout: 240_000 },
    })) as PublicKeyCredential;
  } catch (e) {
    return { inside: false, trouble: troubleOf(e) };
  }
  const answer = shown.response as AuthenticatorAssertionResponse;
  const body = JSON.stringify({
    id: toText(shown.rawId),
    client: toText(answer.clientDataJSON),
    data: toText(answer.authenticatorData),
    signature: toText(answer.signature),
  });
  try {
    await request("/api/login/passkey", { method: "POST", headers: { "Content-Type": "application/json" }, body });
    return { inside: true, trouble: "" };
  } catch (e) {
    return { inside: false, trouble: refusalOf(e instanceof HttpError ? e.status : 0) };
  }
}
export function refusalOf(status: number): string {
  if (status === 401) return "This passkey is not known here any more. Log in with your password.";
  if (status === 409) return "That took too long. Press the button again.";
  if (status === 429) return "Too many attempts. Wait a moment and try again.";
  return NO_ANSWER;
}
const NO_ANSWER = "The recorder does not answer. Try again in a moment.";
