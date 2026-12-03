// Track program: the talks one laptop runs in a room, in order, with times.
// Spec: docs/superpowers/specs/2026-12-03-track-program-design.md

export interface ProgramTalk {
  id: string;
  start: string; // "HH:MM"
  title: string;
  speaker: string;
  path: string | null;
  talkMin: number;
  qaMin: number;
}

export interface Program {
  track: string;
  talks: ProgramTalk[];
}

export const EMPTY_PROGRAM: Program = { track: "", talks: [] };
const FIRST_START = "10:00";
const STORAGE_KEY = "presenter-kit.program";

function minutesOf(hhmm: string): number {
  const [h, m] = hhmm.split(":").map(Number);
  return h * 60 + m;
}

function hhmmOf(minutes: number): string {
  const day = ((minutes % 1440) + 1440) % 1440;
  return `${String(Math.floor(day / 60)).padStart(2, "0")}:${String(day % 60).padStart(2, "0")}`;
}

export function talkEnd(talk: ProgramTalk): string {
  return hhmmOf(minutesOf(talk.start) + talk.talkMin + talk.qaMin);
}

export function addTalk(program: Program, defaults: { talkMin: number; qaMin: number }, id: string): Program {
  const last = program.talks.at(-1);
  const talk: ProgramTalk = {
    id,
    start: last ? talkEnd(last) : FIRST_START,
    title: "",
    speaker: "",
    path: null,
    talkMin: defaults.talkMin,
    qaMin: defaults.qaMin,
  };
  return { ...program, talks: [...program.talks, talk] };
}

export function moveTalk(program: Program, from: number, to: number): Program {
  const talks = [...program.talks];
  if (from < 0 || from >= talks.length || to < 0 || to >= talks.length) return program;
  const [moved] = talks.splice(from, 1);
  talks.splice(to, 0, moved);
  return { ...program, talks };
}

/** Indices of talks that start before the previous one ends. */
export function overlaps(program: Program): number[] {
  return program.talks.flatMap((talk, i) => {
    const prev = program.talks[i - 1];
    return prev && minutesOf(talk.start) < minutesOf(prev.start) + prev.talkMin + prev.qaMin ? [i] : [];
  });
}

/** The talk after the current one; the first one before any has started. */
export function nextTalkIndex(program: Program, currentIndex: number | null): number | null {
  const next = currentIndex === null ? 0 : currentIndex + 1;
  return next < program.talks.length ? next : null;
}

export class ProgramFileError extends Error {}

export function parseProgram(text: string): Program {
  let raw: unknown;
  try {
    raw = JSON.parse(text);
  } catch {
    throw new ProgramFileError("Файл программы повреждён: это не JSON.");
  }
  const fail = (what: string): never => {
    throw new ProgramFileError(`Файл программы неверный: ${what}.`);
  };
  if (typeof raw !== "object" || raw === null) fail("ожидался объект программы");
  const { track, talks } = raw as Record<string, unknown>;
  if (typeof track !== "string") fail("нет названия трека");
  if (!Array.isArray(talks)) fail("нет списка докладов");
  return {
    track: track as string,
    talks: (talks as unknown[]).map((value, i) => {
      const n = i + 1;
      const t = (typeof value === "object" && value !== null ? value : fail(`доклад ${n} — не объект`)) as Record<string, unknown>;
      const text = (key: string) => (typeof t[key] === "string" ? (t[key] as string) : fail(`у доклада ${n} нет поля «${key}»`));
      const minutes = (key: string) =>
        Number.isInteger(t[key]) && (t[key] as number) >= 0 ? (t[key] as number) : fail(`у доклада ${n} неверное «${key}»`);
      const start = text("start");
      if (!/^([01]\d|2[0-3]):[0-5]\d$/.test(start)) fail(`у доклада ${n} время «${start}» не в формате ЧЧ:ММ`);
      if (t.path !== null && typeof t.path !== "string") fail(`у доклада ${n} неверный путь к файлу`);
      return {
        id: text("id"),
        start,
        title: text("title"),
        speaker: text("speaker"),
        path: t.path as string | null,
        talkMin: minutes("talkMin"),
        qaMin: minutes("qaMin"),
      };
    }),
  };
}

export function loadStoredProgram(): Program {
  const stored = localStorage.getItem(STORAGE_KEY);
  if (!stored) return EMPTY_PROGRAM;
  try {
    return parseProgram(stored);
  } catch {
    return EMPTY_PROGRAM; // a broken stored copy must not lock the app out
  }
}

export function storeProgram(program: Program): void {
  localStorage.setItem(STORAGE_KEY, JSON.stringify(program));
}
