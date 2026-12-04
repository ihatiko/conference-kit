import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { renderSlideInto } from "./src/shared/render-slide";
import type { SlideChangedPayload, SlideLike } from "./src/shared/types";
import type { InterludePayload, InterludeTalk } from "./src/program-panel";
import { nextFrame, splashImageUrl, type SplashPayload } from "./src/splash";

const stage = document.getElementById("stage")!;
const overlay = document.getElementById("notes-export-overlay")!;
const confirmButton = document.getElementById("notes-export-confirm")!;

// Confirming one deck that looks like a notes export says nothing about
// the next deck: it is asked again for each deck opened.
let confirmed = false;
let shownDeck: number | null = null;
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

let currentIndex = 0;
let currentPage: number | null = null;

// The projector's copy of a live HTML deck is the one whose clicks count:
// the app's next/prev step through a page's clicks before leaving it.
stage.addEventListener("web-clicks", (event) => {
  const { page, clicks } = (event as CustomEvent<{ page: number; clicks: number }>).detail;
  // a late report from the page just left must not land on the new slide
  if (page === currentPage) void invoke("set_web_clicks", { index: currentIndex, clicks });
});

listen<SlideChangedPayload>("slide-changed", (event) => {
  if (event.payload.deck_id !== shownDeck) {
    shownDeck = event.payload.deck_id;
    confirmed = false;
  }
  currentIndex = event.payload.current_index;
  const { content } = event.payload.current;
  currentPage = content.kind === "Web" ? content.page : null;
  showSlide(event.payload.current, event.payload.current_frame);
});

// ---- Interlude between talks (track program) --------------------------------
const interlude = document.getElementById("interlude")!;
const interludeTitle = document.getElementById("interlude-title")!;
const interludeSub = document.getElementById("interlude-sub")!;
const interludeLater = document.getElementById("interlude-later")!;
const interludeTrack = document.getElementById("interlude-track")!;
const interludeClock = document.getElementById("interlude-clock")!;
let clockTimer: ReturnType<typeof setInterval> | undefined;

function tickClock(): void {
  interludeClock.textContent = new Date().toLocaleTimeString("ru-RU", { hour: "2-digit", minute: "2-digit" });
}

function laterItem(talk: InterludeTalk): HTMLLIElement {
  const li = document.createElement("li");
  const time = document.createElement("time");
  time.textContent = talk.start;
  const what = document.createElement("span");
  what.textContent = talk.speaker ? `${talk.title} — ${talk.speaker}` : talk.title;
  li.append(time, what);
  return li;
}

function fillInterlude(payload: NonNullable<InterludePayload>): void {
  const { next } = payload;
  interludeTitle.textContent = next ? next.title : "На сегодня всё";
  interludeSub.textContent = "";
  if (next) {
    interludeSub.append("Далее в ");
    const at = document.createElement("b");
    at.textContent = next.start;
    interludeSub.append(at, next.speaker ? ` — ${next.speaker}` : "");
  } else {
    interludeSub.textContent = "Спасибо, что были с нами";
  }
  interludeLater.replaceChildren(...payload.later.map(laterItem));
  interludeTrack.textContent = payload.track;
  tickClock();
  clockTimer = setInterval(tickClock, 10_000);
}

// ---- Splash: pictures in turn, then the program's card ----------------------
const splash = document.getElementById("splash")!;
let rotation: ReturnType<typeof setInterval> | undefined;
let shownFrame = 0;
// each splash event supersedes the pictures an earlier one is still loading
let splashGeneration = 0;

function showFrame(frames: Element[], index: number): void {
  frames.forEach((frame, i) => frame.classList.toggle("is-shown", i === index));
}

listen<SplashPayload>("splash", async ({ payload }) => {
  const generation = ++splashGeneration;
  clearInterval(clockTimer);
  clearInterval(rotation);
  if (!payload) {
    splash.classList.remove("is-shown");
    return;
  }
  // a picture whose file is gone is skipped, not shown broken
  const urls = (await Promise.allSettled(payload.images.map(splashImageUrl)))
    .flatMap((result) => (result.status === "fulfilled" ? [result.value] : []));
  if (generation !== splashGeneration) return;
  // pictures already up are kept, so the one on screen does not blink
  const existing = new Map([...splash.querySelectorAll<HTMLImageElement>("img.splash-frame")].map((img) => [img.src, img]));
  const pictures = urls.map((url) => {
    const kept = existing.get(url);
    existing.delete(url);
    if (kept) return kept;
    const img = document.createElement("img");
    img.className = "splash-frame";
    img.src = url;
    img.alt = "";
    return img;
  });
  existing.forEach((img) => img.remove());
  interlude.before(...pictures);
  const frames: Element[] = [...pictures];
  if (payload.program) {
    fillInterlude(payload.program);
    frames.push(interlude);
  }
  // the frame on screen stays on screen when only the program changed
  shownFrame = shownFrame < frames.length ? shownFrame : 0;
  interlude.classList.remove("is-shown");
  showFrame(frames, shownFrame);
  splash.classList.add("is-shown");
  if (frames.length > 1) {
    rotation = setInterval(() => {
      shownFrame = nextFrame(shownFrame, frames.length);
      showFrame(frames, shownFrame);
    }, payload.intervalSec * 1000);
  }
});
