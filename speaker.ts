import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { renderSlideInto } from "./src/shared/render-slide";
import { keyToAction } from "./src/shared/keymap";
import { openPresentationFlow } from "./src/open-presentation";
import type { SlideChangedPayload, SlideLike } from "./src/shared/types";

// E2E testing bridge (@wdio/tauri-service). No-ops without the wdio-e2e
// Cargo feature's backend plugin, which is never compiled into a normal
// `tauri dev`/`tauri build`.
import("@wdio/tauri-plugin").catch(() => {});

const nextSlideEl = document.getElementById("next-slide")!;
const notesEl = document.getElementById("notes")!;
const timerEl = document.getElementById("timer")!;
const thumbnailsEl = document.getElementById("thumbnails")!;
const slideCounterEl = document.getElementById("slide-counter")!;
const errorBanner = document.getElementById("error-banner")!;
const openButton = document.getElementById("open-button")!;
const filenameEl = document.getElementById("filename")!;

let thumbnails: SlideLike[] = [];
let currentIndex = 0;

export async function loadThumbnails(): Promise<void> {
  thumbnails = await invoke<SlideLike[]>("get_deck_summary");
  renderThumbnails(currentIndex);
}

function formatElapsed(totalSeconds: number): string {
  const minutes = Math.floor(totalSeconds / 60).toString().padStart(2, "0");
  const seconds = (totalSeconds % 60).toString().padStart(2, "0");
  return `${minutes}:${seconds}`;
}

function renderThumbnails(currentIndex: number) {
  thumbnailsEl.innerHTML = "";
  thumbnails.forEach((slide, i) => {
    const thumb = document.createElement("div");
    thumb.className = i === currentIndex ? "thumb thumb-active" : "thumb";
    renderSlideInto(thumb, slide);
    thumb.addEventListener("click", () => {
      void invoke("go_to_slide", { index: i });
    });
    thumbnailsEl.appendChild(thumb);
  });
}

listen<SlideChangedPayload>("slide-changed", (event) => {
  const { current, next, current_index, slide_count, elapsed_seconds } = event.payload;
  currentIndex = current_index;
  renderSlideInto(nextSlideEl, next);
  notesEl.textContent = current.notes ?? "";
  timerEl.textContent = formatElapsed(elapsed_seconds);
  slideCounterEl.textContent = `Слайд ${current_index + 1} из ${slide_count}`;
  renderThumbnails(current_index);
});

window.addEventListener("keydown", (e) => {
  const action = keyToAction(e.key);
  if (!action) return;
  e.preventDefault();
  void invoke(action === "next" ? "next_slide" : "prev_slide");
});

openButton.addEventListener("click", () => {
  void openPresentationFlow((message) => {
    errorBanner.textContent = message;
    errorBanner.style.display = "block";
  }).then((result) => {
    if (result) {
      errorBanner.style.display = "none";
      filenameEl.textContent = result.filename;
      void loadThumbnails();
    }
  });
});
