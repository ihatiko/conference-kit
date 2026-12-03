// The track program editor in the speaker window, and the interlude it sends
// to the room. Spec: docs/superpowers/specs/2026-12-03-track-program-design.md
import { invoke } from "@tauri-apps/api/core";
import { emit } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import {
  addTalk,
  loadStoredProgram,
  moveTalk,
  nextTalkIndex,
  overlaps,
  parseProgram,
  ProgramFileError,
  storeProgram,
  type Program,
  type ProgramTalk,
} from "./program";
import { PRESENTATION_EXTENSIONS } from "./open-presentation";
import { loadDefaultDurationsMin } from "./timer-settings";

export interface InterludeTalk {
  start: string;
  title: string;
  speaker: string;
}

/** What the room sees between talks; `null` takes the interlude down. */
export type InterludePayload = { track: string; next: InterludeTalk | null; later: InterludeTalk[] } | null;

const LATER_SHOWN = 4;

const panel = document.getElementById("program-panel")!;
const scroll = document.getElementById("program-scroll")!;
const trackInput = document.getElementById("program-track") as HTMLInputElement;
const errorEl = document.getElementById("program-error")!;
const programButton = document.getElementById("program-button")!;
const interludeButton = document.getElementById("interlude-button")!;

let program: Program = loadStoredProgram();
let currentTalk: number | null = null;
let interludeShown = false;
let dragFrom: number | null = null;

const ICON_GRIP = `<svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><circle cx="9" cy="6" r="1.6"/><circle cx="15" cy="6" r="1.6"/><circle cx="9" cy="12" r="1.6"/><circle cx="15" cy="12" r="1.6"/><circle cx="9" cy="18" r="1.6"/><circle cx="15" cy="18" r="1.6"/></svg>`;
const ICON_FILE = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/></svg>`;
const ICON_REMOVE = `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="3 6 5 6 21 6"/><path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"/><path d="M10 11v6M14 11v6"/><path d="M9 6V4a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2"/></svg>`;

function setProgram(next: Program, rerender = true): void {
  program = next;
  storeProgram(program);
  interludeButton.classList.toggle("hidden", program.talks.length === 0);
  if (rerender) render();
  if (interludeShown) void sendInterlude();
}

function updateTalk(index: number, change: Partial<ProgramTalk>, rerender = false): void {
  const talks = program.talks.map((t, i) => (i === index ? { ...t, ...change } : t));
  setProgram({ ...program, talks }, rerender);
}

function asInterludeTalk({ start, title, speaker }: ProgramTalk): InterludeTalk {
  return { start, title: title || "Без названия", speaker };
}

async function sendInterlude(): Promise<void> {
  const next = nextTalkIndex(program, currentTalk);
  const payload: InterludePayload = {
    track: program.track,
    next: next === null ? null : asInterludeTalk(program.talks[next]),
    later: next === null ? [] : program.talks.slice(next + 1, next + 1 + LATER_SHOWN).map(asInterludeTalk),
  };
  await emit("interlude", payload);
}

async function setInterlude(shown: boolean): Promise<void> {
  interludeShown = shown;
  interludeButton.setAttribute("aria-pressed", String(shown));
  interludeButton.textContent = shown ? "Скрыть заставку" : "Заставка";
  if (shown) await sendInterlude();
  else await emit("interlude", null);
}

function cell(row: HTMLTableRowElement, className = ""): HTMLTableCellElement {
  const td = row.insertCell();
  if (className) td.className = className;
  return td;
}

function textInput(value: string, placeholder: string, label: string, onInput: (v: string) => void): HTMLInputElement {
  const input = document.createElement("input");
  input.type = "text";
  input.value = value;
  input.placeholder = placeholder;
  input.setAttribute("aria-label", label);
  input.addEventListener("input", () => onInput(input.value));
  return input;
}

function minutesInput(value: number, label: string, onChange: (v: number) => void): HTMLInputElement {
  const input = document.createElement("input");
  input.type = "number";
  input.min = "0";
  input.step = "1";
  input.value = String(value);
  input.setAttribute("aria-label", label);
  input.addEventListener("change", () => {
    const minutes = Number(input.value);
    if (Number.isInteger(minutes) && minutes >= 0) onChange(minutes);
    else input.value = String(value);
  });
  return input;
}

function render(): void {
  trackInput.value = program.track;
  scroll.innerHTML = "";
  if (program.talks.length === 0) {
    scroll.innerHTML = `<div class="program-empty"><strong>В программе пока нет докладов</strong>Добавьте доклады трека по порядку: время начала, название, докладчика и файл. Между докладами зал увидит заставку с тем, что будет дальше.</div>`;
    return;
  }
  const overlapping = new Set(overlaps(program));
  const table = document.createElement("table");
  table.className = "program-table";
  table.innerHTML = `<thead><tr><th class="col-handle" aria-label="Порядок"></th><th class="col-time">Начало</th><th>Доклад</th><th class="col-speaker">Докладчик</th><th class="col-file">Файл</th><th class="col-min">Доклад, мин</th><th class="col-min">Вопросы, мин</th><th class="col-actions"></th></tr></thead>`;
  const body = table.createTBody();

  program.talks.forEach((talk, i) => {
    const row = body.insertRow();
    row.classList.toggle("is-current", i === currentTalk);
    row.classList.toggle("is-overlap", overlapping.has(i));

    const handle = document.createElement("button");
    handle.type = "button";
    handle.className = "program-handle";
    handle.draggable = true;
    handle.innerHTML = ICON_GRIP;
    handle.setAttribute("aria-label", `Переместить доклад ${i + 1}: стрелки вверх и вниз`);
    handle.addEventListener("dragstart", (e) => {
      dragFrom = i;
      e.dataTransfer?.setData("text/plain", String(i));
    });
    handle.addEventListener("keydown", (e) => {
      const to = e.key === "ArrowUp" ? i - 1 : e.key === "ArrowDown" ? i + 1 : null;
      if (to === null || to < 0 || to >= program.talks.length) return;
      e.preventDefault();
      moveCurrent(i, to);
      setProgram(moveTalk(program, i, to));
      (scroll.querySelectorAll(".program-handle")[to] as HTMLElement | undefined)?.focus();
    });
    row.addEventListener("dragover", (e) => {
      if (dragFrom === null) return;
      e.preventDefault();
      row.classList.add("is-drop-target");
    });
    row.addEventListener("dragleave", () => row.classList.remove("is-drop-target"));
    row.addEventListener("drop", (e) => {
      e.preventDefault();
      if (dragFrom !== null && dragFrom !== i) {
        moveCurrent(dragFrom, i);
        setProgram(moveTalk(program, dragFrom, i));
      }
      dragFrom = null;
    });
    handle.addEventListener("dragend", () => {
      dragFrom = null;
      scroll.querySelectorAll(".is-drop-target").forEach((el) => el.classList.remove("is-drop-target"));
    });
    cell(row, "col-handle").appendChild(handle);

    const time = document.createElement("input");
    time.type = "time";
    time.value = talk.start;
    time.required = true;
    time.setAttribute("aria-label", `Начало доклада ${i + 1}`);
    time.addEventListener("change", () => {
      if (time.value) updateTalk(i, { start: time.value }, true);
      else time.value = talk.start;
    });
    cell(row).appendChild(time);

    cell(row).appendChild(textInput(talk.title, "Название доклада", `Название доклада ${i + 1}`, (title) => updateTalk(i, { title })));
    cell(row).appendChild(textInput(talk.speaker, "Имя докладчика", `Докладчик ${i + 1}`, (speaker) => updateTalk(i, { speaker })));

    const file = document.createElement("button");
    file.type = "button";
    file.className = talk.path ? "program-file file-chosen" : "program-file";
    file.innerHTML = `${ICON_FILE}<span></span>`;
    file.querySelector("span")!.textContent = talk.path ? (talk.path.split(/[\\/]/).pop() ?? talk.path) : "Выбрать файл…";
    if (talk.path) file.title = talk.path;
    file.addEventListener("click", async () => {
      const path = await open({ multiple: false, title: "Файл доклада", filters: [{ name: "Presentations", extensions: PRESENTATION_EXTENSIONS }] });
      if (typeof path === "string") updateTalk(i, { path }, true);
    });
    cell(row).appendChild(file);

    cell(row).appendChild(minutesInput(talk.talkMin, `Длительность доклада ${i + 1}, минут`, (talkMin) => updateTalk(i, { talkMin }, true)));
    cell(row).appendChild(minutesInput(talk.qaMin, `Вопросы после доклада ${i + 1}, минут`, (qaMin) => updateTalk(i, { qaMin }, true)));

    const actions = document.createElement("div");
    actions.className = "program-row-actions";
    if (i === currentTalk) {
      const live = document.createElement("span");
      live.className = "program-live";
      live.textContent = "Идёт";
      actions.appendChild(live);
    }
    const start = document.createElement("button");
    start.type = "button";
    start.className = "program-start";
    start.textContent = "Начать";
    start.disabled = !talk.path;
    start.title = talk.path ? "" : "Сначала выберите файл доклада";
    start.addEventListener("click", () => void startTalk(i));
    actions.appendChild(start);
    const remove = document.createElement("button");
    remove.type = "button";
    remove.className = "program-remove";
    remove.innerHTML = ICON_REMOVE;
    remove.setAttribute("aria-label", `Удалить доклад ${i + 1}`);
    remove.addEventListener("click", () => {
      if (currentTalk !== null) currentTalk = i === currentTalk ? null : currentTalk > i ? currentTalk - 1 : currentTalk;
      setProgram({ ...program, talks: program.talks.filter((_, j) => j !== i) });
    });
    actions.appendChild(remove);
    cell(row, "col-actions").appendChild(actions);
  });
  scroll.appendChild(table);
}

// The talk that is on keeps its mark when rows move around it.
function moveCurrent(from: number, to: number): void {
  if (currentTalk === null) return;
  if (currentTalk === from) currentTalk = to;
  else if (from < currentTalk && to >= currentTalk) currentTalk -= 1;
  else if (from > currentTalk && to <= currentTalk) currentTalk += 1;
}

let onStart: (talk: ProgramTalk) => Promise<boolean> = async () => false;

async function startTalk(index: number): Promise<void> {
  errorEl.textContent = "";
  if (await onStart(program.talks[index])) {
    currentTalk = index;
    await setInterlude(false);
    setPanelOpen(false);
    render();
  }
}

function setPanelOpen(opened: boolean): void {
  panel.classList.toggle("hidden", !opened);
  document.body.classList.toggle("program-open", opened);
  programButton.setAttribute("aria-pressed", String(opened));
  if (opened) render();
}

/**
 * `startTalk` opens a talk's file with its durations and resolves whether
 * it opened; errors are the caller's to show.
 */
export function initProgramPanel(startTalkFile: (talk: ProgramTalk) => Promise<boolean>): void {
  onStart = startTalkFile;
  interludeButton.classList.toggle("hidden", program.talks.length === 0);
  programButton.addEventListener("click", () => setPanelOpen(panel.classList.contains("hidden")));
  document.getElementById("program-done")!.addEventListener("click", () => setPanelOpen(false));
  interludeButton.addEventListener("click", () => void setInterlude(!interludeShown));
  trackInput.addEventListener("input", () => setProgram({ ...program, track: trackInput.value }, false));
  document.getElementById("program-add")!.addEventListener("click", () => {
    setProgram(addTalk(program, loadDefaultDurationsMin(), crypto.randomUUID()));
    (scroll.querySelectorAll<HTMLInputElement>('input[type="text"]')[(program.talks.length - 1) * 2])?.focus();
  });
  document.getElementById("program-save")!.addEventListener("click", async () => {
    errorEl.textContent = "";
    try {
      await invoke<boolean>("save_program", { json: JSON.stringify(program, null, 2), suggestedName: `${program.track || "Программа"}.json` });
    } catch (e) {
      errorEl.textContent = `Не удалось сохранить программу: ${String(e)}`;
    }
  });
  document.getElementById("program-load")!.addEventListener("click", async () => {
    errorEl.textContent = "";
    try {
      const text = await invoke<string | null>("load_program");
      if (text === null) return;
      const loaded = parseProgram(text);
      currentTalk = null;
      setProgram(loaded);
    } catch (e) {
      errorEl.textContent = e instanceof ProgramFileError ? e.message : `Не удалось открыть программу: ${String(e)}`;
    }
  });
}
