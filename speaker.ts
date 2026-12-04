import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { renderSlideInto, disposeSlideRender } from "./src/shared/render-slide";
import { keyToAction } from "./src/shared/keymap";
import { openPresentationFile, openPresentationFlow } from "./src/open-presentation";
import { initProgramPanel, programCard } from "./src/program-panel";
import { initSplashPanel, setSplashShown } from "./src/splash-panel";
import { computeRemainingSeconds, formatRemaining } from "./src/timer";
import { computeGridLayout } from "./src/grid-layout";
import { loadGridPreset } from "./src/grid-settings";
import type { SlideChangedPayload, SlideLike, TimerSnapshot } from "./src/shared/types";

// E2E testing bridge (@wdio/tauri-service). No-ops without the wdio-e2e
// Cargo feature's backend plugin, which is never compiled into a normal
// `tauri dev`/`tauri build`.
import("@wdio/tauri-plugin").catch(() => {});

const bodyEl = document.querySelector(".body") as HTMLElement;
const currentSlideEl = document.getElementById("current-slide")!;
const currentColEl = document.getElementById("current-col")!;
const nextSlideEl = document.getElementById("next-slide")!;
const notesEl = document.getElementById("notes")!;
const notesColEl = document.getElementById("notes-col")!;
const timerEl = document.getElementById("timer")!;
const timerStartButton = document.getElementById("timer-start-button")!;
const timerQaButton = document.getElementById("timer-qa-button")!;
const timerFinishButton = document.getElementById("timer-finish-button")!;
const thumbnailsEl = document.getElementById("thumbnails")!;
const slideCounterEl = document.getElementById("slide-counter")!;
const errorBanner = document.getElementById("error-banner")!;
const openButton = document.getElementById("open-button")!;
const filenameEl = document.getElementById("filename")!;

let thumbnails: SlideLike[] = [];
let currentIndex = 0;

let lastSnapshot: TimerSnapshot | null = null;
let lastReceivedAtMs = 0;
let qaAutoStartRequested = false;
let splashAutoShown = false;

function applyGridLayout(hasNotes: boolean) {
  const preset = loadGridPreset();
  const layout = computeGridLayout(preset, hasNotes);
  bodyEl.style.gridTemplateColumns = layout.gridTemplateColumns;
  bodyEl.style.gridTemplateRows = layout.gridTemplateRows;
  bodyEl.style.gridTemplateAreas = layout.gridTemplateAreas;
  currentColEl.classList.toggle("hidden", preset === "compact");
  notesColEl.classList.toggle("hidden", !hasNotes);
}

applyGridLayout(false);

export async function loadThumbnails(): Promise<void> {
  thumbnails = await invoke<SlideLike[]>("get_deck_summary");
  renderThumbnails(currentIndex);
}

function addSlideNumberBadge(container: HTMLElement, number: number, className: string): void {
  const badge = document.createElement("div");
  badge.className = className;
  badge.textContent = String(number);
  container.appendChild(badge);
}

function updateActiveThumbnail(currentIndex: number): void {
  Array.from(thumbnailsEl.children).forEach((child, i) => {
    child.classList.toggle("thumb-active", i === currentIndex);
  });
}

function renderThumbnails(currentIndex: number) {
  Array.from(thumbnailsEl.children).forEach((child) => disposeSlideRender(child as HTMLElement));
  thumbnailsEl.innerHTML = "";
  thumbnails.forEach((slide, i) => {
    const thumb = document.createElement("div");
    thumb.className = i === currentIndex ? "thumb thumb-active" : "thumb";
    // Must be attached to the DOM before renderSlideInto measures it for
    // pptx scaling (clientWidth/offsetWidth are 0 on a detached element).
    thumbnailsEl.appendChild(thumb);
    renderSlideInto(thumb, slide, 0, false);
    addSlideNumberBadge(thumb, i + 1, "slide-number-badge");
    thumb.setAttribute("role", "button");
    thumb.tabIndex = 0;
    thumb.setAttribute("aria-label", `Перейти к слайду ${i + 1}`);
    thumb.addEventListener("click", () => {
      void invoke("go_to_slide", { index: i });
    });
    thumb.addEventListener("keydown", (e) => {
      if (e.key !== "Enter" && e.key !== " ") return;
      e.preventDefault();
      void invoke("go_to_slide", { index: i });
    });
  });
}

function applyTimerSnapshot(snapshot: TimerSnapshot) {
  lastSnapshot = snapshot;
  lastReceivedAtMs = Date.now();
  if (snapshot.phase === "talk") qaAutoStartRequested = false;
  if (snapshot.phase !== "qa") splashAutoShown = false;
  timerStartButton.classList.toggle("hidden", snapshot.phase !== "setup");
  timerQaButton.classList.toggle("hidden", snapshot.phase !== "talk");
  timerFinishButton.classList.toggle("hidden", snapshot.phase !== "qa");
  renderTimer();
}

function renderTimer() {
  if (!lastSnapshot) return;
  const deltaSec = (Date.now() - lastReceivedAtMs) / 1000;
  const remaining = computeRemainingSeconds(lastSnapshot, deltaSec);
  timerEl.textContent = formatRemaining(remaining);
  timerEl.classList.toggle("timer-overtime", remaining < 0);
  if (lastSnapshot.phase === "talk" && remaining <= 0 && !qaAutoStartRequested) {
    qaAutoStartRequested = true;
    void invoke("start_qa");
  }
  // the talk is over once its questions' time is: the room goes back to the splash, once
  if (lastSnapshot.phase === "qa" && remaining <= 0 && !splashAutoShown) {
    splashAutoShown = true;
    void setSplashShown(true);
  }
}

setInterval(renderTimer, 1000);

listen<SlideChangedPayload>("slide-changed", (event) => {
  const { current, next, current_index, current_frame, slide_count, timer, deck_has_notes } = event.payload;
  currentIndex = current_index;
  if (loadGridPreset() !== "compact") {
    renderSlideInto(currentSlideEl, current, current_frame);
    addSlideNumberBadge(currentSlideEl, current_index + 1, "next-slide-number");
  }
  renderSlideInto(nextSlideEl, next, 0);
  if (next) addSlideNumberBadge(nextSlideEl, current_index + 2, "next-slide-number");
  notesEl.textContent = current.notes ?? "";
  applyGridLayout(deck_has_notes);
  slideCounterEl.textContent = `Слайд ${current_index + 1} из ${slide_count}`;
  updateActiveThumbnail(current_index);
  applyTimerSnapshot(timer);
});

listen<TimerSnapshot>("timer-changed", (event) => {
  applyTimerSnapshot(event.payload);
});

window.addEventListener("keydown", (e) => {
  // Typing in the program panel, or working a button or field from the
  // keyboard, must not move the slide on the projector.
  if (e.defaultPrevented || (e.target as Element | null)?.closest?.("input, textarea, select, button, [role='button'], [contenteditable]")) return;
  const action = keyToAction(e.key);
  if (!action) return;
  e.preventDefault();
  void invoke(action === "next" ? "next_slide" : "prev_slide");
});

timerStartButton.addEventListener("click", () => {
  void setSplashShown(false);
  void invoke("start_timer");
});

// The talk is over before its questions' time is: same as when that runs out.
timerFinishButton.addEventListener("click", () => {
  void setSplashShown(true);
  void invoke("finish_talk");
});

timerQaButton.addEventListener("click", () => {
  void invoke("start_qa");
});

function showError(message: string): void {
  errorBanner.textContent = message;
  errorBanner.style.display = "block";
}

function opened(result: { filename: string } | null, title?: string): boolean {
  if (!result) return false;
  errorBanner.style.display = "none";
  filenameEl.textContent = title || result.filename;
  void loadThumbnails();
  return true;
}

openButton.addEventListener("click", () => {
  void openPresentationFlow(showError).then((result) => opened(result));
});

initSplashPanel(programCard);

initProgramPanel(async (talk) => {
  if (!talk.path) return false;
  const result = await openPresentationFile(talk.path, talk.talkMin, talk.qaMin, showError);
  return opened(result, [talk.title, talk.speaker].filter(Boolean).join(" — "));
});
