const STORAGE_KEY_TALK = "presenter-kit:talk-duration-min";
const STORAGE_KEY_QA = "presenter-kit:qa-duration-min";
const DEFAULT_TALK_MIN = 30;
const DEFAULT_QA_MIN = 15;

export function parseDurationMinutes(raw: string): number | null {
  if (raw.trim() === "") return null;
  const n = Number(raw);
  if (!Number.isInteger(n) || n <= 0) return null;
  return n;
}

export function loadDefaultDurationsMin(): { talkMin: number; qaMin: number } {
  const talkMin = parseDurationMinutes(localStorage.getItem(STORAGE_KEY_TALK) ?? "") ?? DEFAULT_TALK_MIN;
  const qaMin = parseDurationMinutes(localStorage.getItem(STORAGE_KEY_QA) ?? "") ?? DEFAULT_QA_MIN;
  return { talkMin, qaMin };
}

export function saveDurationsMin(talkMin: number, qaMin: number): void {
  localStorage.setItem(STORAGE_KEY_TALK, String(talkMin));
  localStorage.setItem(STORAGE_KEY_QA, String(qaMin));
}
