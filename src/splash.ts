// Splash pictures the room sees between talks, shared by both windows.
// Spec: docs/superpowers/specs/2026-12-04-splash-images-design.md
import { invoke } from "@tauri-apps/api/core";
import type { InterludePayload } from "./program-panel";

export interface SplashSettings {
  images: string[];
  intervalSec: number;
}

/** What the room's splash shows; `null` takes it down. */
export type SplashPayload = (SplashSettings & { program: InterludePayload }) | null;

export const SPLASH_EXTENSIONS = ["png", "jpg", "jpeg", "webp", "gif"];
export const MIN_INTERVAL_SEC = 3;
export const MAX_INTERVAL_SEC = 600;
const DEFAULT_INTERVAL_SEC = 10;
const STORAGE_KEY = "presenter-kit.splash";

export function clampInterval(seconds: number): number {
  if (!Number.isFinite(seconds)) return DEFAULT_INTERVAL_SEC;
  return Math.min(MAX_INTERVAL_SEC, Math.max(MIN_INTERVAL_SEC, Math.round(seconds)));
}

/** Stored settings, or the defaults for anything missing or malformed. */
export function parseSplashSettings(raw: string | null): SplashSettings {
  const defaults = { images: [], intervalSec: DEFAULT_INTERVAL_SEC };
  if (!raw) return defaults;
  try {
    const value = JSON.parse(raw) as Partial<SplashSettings>;
    return {
      images: Array.isArray(value.images) ? value.images.filter((p): p is string => typeof p === "string") : [],
      intervalSec: typeof value.intervalSec === "number" ? clampInterval(value.intervalSec) : DEFAULT_INTERVAL_SEC,
    };
  } catch {
    return defaults;
  }
}

export function loadSplashSettings(): SplashSettings {
  return parseSplashSettings(localStorage.getItem(STORAGE_KEY));
}

export function storeSplashSettings(settings: SplashSettings): void {
  localStorage.setItem(STORAGE_KEY, JSON.stringify(settings));
}

/** The frame after `current` of `count`, round and round. */
export function nextFrame(current: number, count: number): number {
  return count === 0 ? 0 : (current + 1) % count;
}

export function fileName(path: string): string {
  return path.split(/[\\/]/).pop() ?? path;
}

const urls = new Map<string, Promise<string>>();

/** A picture as a `Blob` URL, read once per path; rejects if the file is gone. */
export function splashImageUrl(path: string): Promise<string> {
  let url = urls.get(path);
  if (!url) {
    url = invoke<ArrayBuffer>("splash_image", { path }).then((bytes) => URL.createObjectURL(new Blob([bytes])));
    // a missing file may come back later: do not remember the failure
    url.catch(() => urls.delete(path));
    urls.set(path, url);
  }
  return url;
}
