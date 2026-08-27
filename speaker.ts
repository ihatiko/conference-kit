import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { renderSlideInto } from "./src/shared/render-slide";
import { keyToAction } from "./src/shared/keymap";
import { openPresentationFlow } from "./src/open-presentation";
import { computeRemainingSeconds, formatRemaining } from "./src/timer";
import { computeGridLayout } from "./src/grid-layout";
import type { GridPreset } from "./src/grid-layout";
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

let gridPreset: GridPreset = "grid";

function applyGridLayout(hasNotes: boolean) {
  const layout = computeGridLayout(gridPreset, hasNotes);
  bodyEl.style.gridTemplateColumns = layout.gridTemplateColumns;
  bodyEl.style.gridTemplateRows = layout.gridTemplateRows;
  bodyEl.style.gridTemplateAreas = layout.gridTemplateAreas;
  currentColEl.classList.toggle("hidden", gridPreset === "compact");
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

function renderThumbnails(currentIndex: number) {
  thumbnailsEl.innerHTML = "";
  thumbnails.forEach((slide, i) => {
    const thumb = document.createElement("div");
    thumb.className = i === currentIndex ? "thumb thumb-active" : "thumb";
    renderSlideInto(thumb, slide);
    addSlideNumberBadge(thumb, i + 1, "slide-number-badge");
    thumb.addEventListener("click", () => {
      void invoke("go_to_slide", { index: i });
    });
    thumbnailsEl.appendChild(thumb);
  });
}

function applyTimerSnapshot(snapshot: TimerSnapshot) {
  lastSnapshot = snapshot;
  lastReceivedAtMs = Date.now();
  if (snapshot.phase === "talk") qaAutoStartRequested = false;
  timerStartButton.classList.toggle("hidden", snapshot.phase !== "setup");
  timerQaButton.classList.toggle("hidden", snapshot.phase !== "talk");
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
}

setInterval(renderTimer, 1000);

listen<SlideChangedPayload>("slide-changed", (event) => {
  const { current, next, current_index, slide_count, timer } = event.payload;
  currentIndex = current_index;
  renderSlideInto(currentSlideEl, current);
  addSlideNumberBadge(currentSlideEl, current_index + 1, "next-slide-number");
  renderSlideInto(nextSlideEl, next);
  if (next) addSlideNumberBadge(nextSlideEl, current_index + 2, "next-slide-number");
  notesEl.textContent = current.notes ?? "";
  notesColEl.classList.toggle("hidden", !current.notes);
  applyGridLayout(!!current.notes);
  slideCounterEl.textContent = `Слайд ${current_index + 1} из ${slide_count}`;
  renderThumbnails(current_index);
  applyTimerSnapshot(timer);
});

listen<TimerSnapshot>("timer-changed", (event) => {
  applyTimerSnapshot(event.payload);
});

window.addEventListener("keydown", (e) => {
  const action = keyToAction(e.key);
  if (!action) return;
  e.preventDefault();
  void invoke(action === "next" ? "next_slide" : "prev_slide");
});

timerStartButton.addEventListener("click", () => {
  void invoke("start_timer");
});

timerQaButton.addEventListener("click", () => {
  void invoke("start_qa");
});

openButton.addEventListener("click", () => {
  void openPresentationFlow((message) => {
    errorBanner.textContent = message;
    errorBanner.style.display = "block";
  }).then((result) => {
    if (result) {
      errorBanner.style.display = "none";
      filenameEl.textContent = result.filename;
      gridPreset = result.gridPreset;
      void loadThumbnails();
    }
  });
});
