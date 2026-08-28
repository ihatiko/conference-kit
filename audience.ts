import { listen } from "@tauri-apps/api/event";
import { renderSlideInto } from "./src/shared/render-slide";
import type { SlideChangedPayload, SlideLike } from "./src/shared/types";

const stage = document.getElementById("stage")!;
const overlay = document.getElementById("notes-export-overlay")!;
const confirmButton = document.getElementById("notes-export-confirm")!;

let confirmed = false;
let pendingSlide: SlideLike | null = null;
let pendingFrame = 0;

confirmButton.addEventListener("click", () => {
  confirmed = true;
  overlay.style.display = "none";
  stage.style.filter = "";
  if (pendingSlide) {
    renderSlideInto(stage, pendingSlide, pendingFrame);
    pendingSlide = null;
  }
});

function showSlide(slide: SlideLike, frame: number): void {
  // Gate synchronously on the per-slide flag already in the payload — no
  // await between deciding to withhold a render and actually withholding
  // it. An async gate here (e.g. checking the whole deck via IPC first)
  // would render the flagged slide onto the projector for however long
  // that round-trip takes, before the blur/overlay catches up — exactly
  // the leak this feature exists to prevent.
  if (slide.is_probably_notes_export && !confirmed) {
    pendingSlide = slide;
    pendingFrame = frame;
    stage.style.filter = "blur(6px) brightness(0.55)";
    overlay.style.display = "flex";
    return; // stage keeps showing whatever was already there, now blurred —
             // never the flagged slide itself, until confirmed.
  }

  pendingSlide = null;
  overlay.style.display = "none";
  stage.style.filter = "";
  renderSlideInto(stage, slide, frame);
}

listen<SlideChangedPayload>("slide-changed", (event) => {
  showSlide(event.payload.current, event.payload.current_frame);
});
