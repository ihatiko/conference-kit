import { invoke } from "@tauri-apps/api/core";
import type { Overlay, SlideContent, SlideLike } from "./types";

// One ResizeObserver per container that currently holds pptx markup, so a
// later renderSlideInto() call into the same container (a new slide, or the
// container going empty) can disconnect the old one instead of leaking it —
// otherwise every slide change on a long-lived container (#current-slide,
// #next-slide) would leave a dead observer still watching that element.
const resizeObservers = new WeakMap<HTMLElement, ResizeObserver>();

// ResizeObserver holds a strong reference to whatever it's observing, so a
// container removed from the DOM without this would never be garbage
// collected — call before discarding a container outright (e.g. clearing
// out a full thumbnail rail) rather than just replacing its slide.
export function disposeSlideRender(container: HTMLElement): void {
  resizeObservers.get(container)?.disconnect();
  resizeObservers.delete(container);
  webViews.delete(container);
}

/**
 * `live: false` is for postage-stamp places (the thumbnail rail): a live
 * HTML page is drawn there as a title card instead of a whole running copy
 * of the deck per thumbnail.
 */
export function renderSlideInto(container: HTMLElement, slide: SlideLike | null, frameIndex = 0, live = true): void {
  resizeObservers.get(container)?.disconnect();
  resizeObservers.delete(container);

  if (slide?.content.kind === "Web" && live) {
    renderWebPage(container, slide.content, frameIndex);
    return;
  }
  webViews.delete(container);

  container.innerHTML = "";
  if (!slide) return;

  if (slide.content.kind === "Image") {
    const img = document.createElement("img");
    img.src = `data:image/png;base64,${slide.content.base64_png}`;
    img.style.width = "100%";
    img.style.height = "100%";
    img.style.objectFit = "contain";
    container.appendChild(img);
  } else if (slide.content.kind === "ImageFrames") {
    const frames = slide.content.base64_pngs;
    const clamped = Math.min(Math.max(frameIndex, 0), frames.length - 1);
    const img = document.createElement("img");
    img.src = `data:image/png;base64,${frames[clamped]}`;
    img.style.width = "100%";
    img.style.height = "100%";
    img.style.objectFit = "contain";
    container.appendChild(img);
  } else if (slide.content.kind === "Web") {
    const card = document.createElement("div");
    card.className = "web-title-card";
    card.textContent = slide.content.title;
    container.appendChild(card);
  } else {
    // pptx2html-core output is self-contained HTML for one slide; build-step
    // click handling inside it is intentionally not wired to app navigation.
    // Nothing in this app ever dispatches a click into slide markup, so
    // elements whose entrance animation is gated on an on-click trigger
    // would otherwise stay in their pre-click (often hidden) state forever.
    container.innerHTML = slide.content.markup;
    disarmLinks(container);
    revealClickGatedElements(container);
    addFontFallbacks(container);
  }

  // Overlays (Task 7/8) composite real video and redrawn charts on top of
  // pptx2html-core's static layout at the pixel position their source shape
  // occupied. Those positions are in the pptx's native pixel space, so they
  // need the same scale/offset the pptx canvas below is fitted with (a
  // no-op scale=1/offset=0 for Image slides, which have no native-canvas
  // mismatch). The container needs `position: relative` as the positioning
  // context for the overlay's `position: absolute`.
  const overlayEls =
    slide.overlays.length > 0
      ? (() => {
          container.style.position = "relative";
          return slide.overlays.map((overlay) => {
            const el = renderOverlay(overlay);
            container.appendChild(el);
            return el;
          });
        })()
      : [];

  if (slide.content.kind === "Html") {
    // The container's box size (a speaker preview, a thumbnail, the
    // audience stage) can change after this slide was rendered into it —
    // most commonly the user resizing the speaker window — independently
    // of any slide change. scalePptxMarkupToFit measures the container's
    // *current* box, so a resize with no new renderSlideInto call would
    // otherwise leave the slide scaled to a stale, no-longer-current size.
    const applyFit = () => {
      const { scale, offsetX, offsetY } = scalePptxMarkupToFit(container);
      overlayEls.forEach((el, i) => positionOverlay(el, slide.overlays[i], scale, offsetX, offsetY));
    };
    applyFit();
    // jsdom (unit tests) has no ResizeObserver and no real layout anyway —
    // clientWidth/offsetWidth are always 0 there, so applyFit's resize path
    // would be a no-op even if it could be attached.
    if (typeof ResizeObserver !== "undefined") {
      const observer = new ResizeObserver(applyFit);
      observer.observe(container);
      resizeObservers.set(container, observer);
    }
  } else {
    overlayEls.forEach((el, i) => positionOverlay(el, slide.overlays[i], 1, 0, 0));
  }
}

// pptx2html-core renders each slide onto a fixed-pixel canvas (`.slide-shell`,
// explicit inline width/height) designed for a full-page multi-slide gallery.
// Embedding one slide into an arbitrarily-sized box (a speaker preview, a
// thumbnail, the audience stage) without rescaling crops it instead of
// fitting it — CSS alone can't shrink a fixed-px absolutely-positioned tree
// to an unknown target size, so this measures the native canvas and scales
// it in JS. Returns what positionOverlay needs to keep overlays aligned with
// the now-scaled slide underneath them.
function scalePptxMarkupToFit(container: HTMLElement): { scale: number; offsetX: number; offsetY: number } {
  const shell = container.querySelector<HTMLElement>(".slide-shell");
  const outer = container.querySelector<HTMLElement>(".pptx-container");
  if (!shell || !outer) return { scale: 1, offsetX: 0, offsetY: 0 };

  const nativeWidth = shell.offsetWidth;
  const nativeHeight = shell.offsetHeight;
  const boxWidth = container.clientWidth;
  const boxHeight = container.clientHeight;
  if (nativeWidth === 0 || nativeHeight === 0 || boxWidth === 0 || boxHeight === 0) {
    return { scale: 1, offsetX: 0, offsetY: 0 };
  }

  const scale = Math.min(boxWidth / nativeWidth, boxHeight / nativeHeight);
  const offsetX = (boxWidth - nativeWidth * scale) / 2;
  const offsetY = (boxHeight - nativeHeight * scale) / 2;

  outer.style.position = "relative";
  outer.style.width = "100%";
  outer.style.height = "100%";
  outer.style.overflow = "hidden";
  outer.style.display = "block";
  outer.style.padding = "0";
  outer.style.gap = "0";

  shell.style.position = "absolute";
  shell.style.left = `${offsetX}px`;
  shell.style.top = `${offsetY}px`;
  shell.style.transform = `scale(${scale})`;
  shell.style.transformOrigin = "top left";

  return { scale, offsetX, offsetY };
}

function renderOverlay(overlay: Overlay): HTMLElement {
  if (overlay.content.kind === "Video") {
    const video = document.createElement("video");
    video.controls = true;
    const source = document.createElement("source");
    source.src = `data:${overlay.content.mime};base64,${overlay.content.base64_data}`;
    source.type = overlay.content.mime;
    video.appendChild(source);
    video.style.position = "absolute";
    return video;
  }
  const img = document.createElement("img");
  img.src = `data:image/png;base64,${overlay.content.base64_png}`;
  img.style.position = "absolute";
  return img;
}

function positionOverlay(el: HTMLElement, overlay: Overlay, scale: number, offsetX: number, offsetY: number): void {
  el.style.left = `${overlay.x_px * scale + offsetX}px`;
  el.style.top = `${overlay.y_px * scale + offsetY}px`;
  el.style.width = `${overlay.width_px * scale}px`;
  el.style.height = `${overlay.height_px * scale}px`;
}

// pptx2html-core emits each run's theme font as a single unfallback'd name
// (e.g. `font-family: 'SB Sans Display Semibold'`), with no generic fallback
// and no embedded @font-face — the library has no option for either. When
// that exact font isn't installed on the viewing machine, the browser falls
// back to its own default (often a serif font), whose different character
// widths make text overflow the shape PowerPoint originally sized for it.
// Appending a system-sans fallback only changes rendering when the named
// font is actually missing — it never affects a font that does resolve.
function addFontFallbacks(container: HTMLElement): void {
  container.querySelectorAll<HTMLElement>('[style*="font-family"]').forEach((el) => {
    if (el.style.fontFamily && !el.style.fontFamily.includes(",")) {
      el.style.fontFamily += ", -apple-system, 'Segoe UI', Arial, sans-serif";
    }
  });
}

// ponytail: sweeps only the opacity/visibility/display inline-style hidden
// patterns; extend here if a real pptx2html-core fixture reveals another one.
function revealClickGatedElements(container: HTMLElement): void {
  container
    .querySelectorAll<HTMLElement>('[style*="opacity"], [style*="visibility"], [style*="display"]')
    .forEach((el) => {
      if (el.style.opacity === "0") el.style.opacity = "1";
      if (el.style.visibility === "hidden") el.style.visibility = "visible";
      if (el.style.display === "none") el.style.display = "";
    });
}

// The markup comes from a file and lands in the app's own window, where a
// `javascript:` link would run with the app's rights: only web links stay.
export function disarmLinks(container: ParentNode): void {
  for (const a of container.querySelectorAll("a")) {
    const href = a.getAttribute("href") ?? a.getAttribute("xlink:href") ?? "";
    if (!/^https?:/i.test(href.trim())) {
      a.removeAttribute("href");
      a.removeAttribute("xlink:href");
    }
  }
}

// ---- Live HTML decks ----------------------------------------------
// Spec: docs/superpowers/specs/2026-12-03-html-decks-design.md
//
// A deck is somebody else's code, so it runs sandboxed: its own opaque
// origin, no way into this window or the app's commands. The app talks to
// it only through postMessage, via a small bridge put into its document.

type WebContent = Extract<SlideContent, { kind: "Web" }>;

interface WebView {
  deck: number;
  keys: boolean;
  frame: HTMLIFrameElement;
  target: { page: number; clicks: number };
  reported: string | null;
}

/** What the bridge inside a deck reports about where it is. */
interface DeckPosition {
  presenterKit: "at";
  page: number;
  clicks: number;
  total: number;
}

// Runs inside the deck before its own scripts. An opaque origin has no
// web storage, and decks reach for it at start-up: in-memory stand-ins
// keep them running. The app's targets arrive as messages. A Slidev deck
// is moved through its own navigation (whose bar is hidden, since the app
// navigates); any other page by arrow keys, counted from its start, once
// it has loaded and had a second to set itself up.
export const DECK_BRIDGE = `<script>(() => {
  const memory = () => { const m = new Map(); return { getItem: (k) => (m.has(k) ? m.get(k) : null), setItem: (k, v) => void m.set(k, String(v)), removeItem: (k) => void m.delete(k), clear: () => m.clear(), key: (i) => [...m.keys()][i] ?? null, get length() { return m.size; } }; };
  for (const name of ["localStorage", "sessionStorage"]) {
    try { void window[name].length; } catch { Object.defineProperty(window, name, { value: memory(), configurable: true }); }
  }
  let target = null;
  let last = "";
  addEventListener("message", (event) => {
    if (event.source === parent && event.data && event.data.presenterKit === "go") target = event.data;
  });
  addEventListener("DOMContentLoaded", () => {
    const style = document.createElement("style");
    style.textContent = ".absolute.bottom-0.left-0.transition.duration-300 { display: none !important; }";
    document.head.appendChild(style);
  });
  let pressed = 0;
  let ready = false;
  addEventListener("load", () => setTimeout(() => { ready = true; }, 1000));
  const report = (page, clicks, total) => {
    const at = page + "/" + clicks + "/" + total;
    if (at !== last) {
      last = at;
      parent.postMessage({ presenterKit: "at", page, clicks, total }, "*");
    }
  };
  const press = (key, keyCode) => {
    const init = { key, code: key, keyCode, which: keyCode, bubbles: true, cancelable: true };
    const at = document.activeElement || document.body || document.documentElement;
    at.dispatchEvent(new KeyboardEvent("keydown", init));
    at.dispatchEvent(new KeyboardEvent("keyup", init));
  };
  setInterval(() => {
    if (!target) return;
    if (target.keys) {
      if (!ready) return;
      if (pressed < target.clicks) { press("ArrowRight", 39); pressed += 1; }
      else if (pressed > target.clicks) { press("ArrowLeft", 37); pressed -= 1; }
      return report(1, pressed, pressed + 1);
    }
    const app = document.querySelector("#app");
    const nav = app && app.__vue_app__ && app.__vue_app__._context.provides["$$slidev-context"];
    if (!nav) return;
    const { page, clicks } = target;
    const wanted = Math.min(clicks, nav.nav.clicksTotal);
    if (nav.nav.currentSlideNo !== page || nav.nav.clicks !== wanted) return void nav.nav.go(page, wanted);
    report(page, nav.nav.clicks, nav.nav.clicksTotal);
  }, 50);
})();</script>`;

export function withDeckBridge(html: string): string {
  const head = /<head[^>]*>/i.exec(html);
  return head ? html.slice(0, head.index + head[0].length) + DECK_BRIDGE + html.slice(head.index + head[0].length) : DECK_BRIDGE + html;
}

// One persistent iframe per place a live deck is shown: changing slides
// navigates inside the running deck instead of reloading 9 MB of app.
const webViews = new WeakMap<HTMLElement, WebView>();

let deckDocument: { deck: number; url: Promise<string> } | null = null;

// The deck's HTML is fetched once per opened deck and per window.
function deckUrl(deck: number): Promise<string> {
  if (deckDocument?.deck !== deck) {
    void deckDocument?.url.then(URL.revokeObjectURL);
    const url = invoke<ArrayBuffer>("web_deck_html").then((bytes) =>
      URL.createObjectURL(new Blob([withDeckBridge(new TextDecoder().decode(bytes))], { type: "text/html" })),
    );
    deckDocument = { deck, url };
  }
  return deckDocument.url;
}

// A page lays itself out by the size it is given: shown small at the
// speaker's desk it would rearrange and stop matching the room. It always
// gets the room's frame, scaled to fit.
const PAGE_WIDTH = 1920;
const PAGE_HEIGHT = 1080;

function fitPage(container: HTMLElement, frame: HTMLIFrameElement): void {
  Object.assign(frame.style, { width: `${PAGE_WIDTH}px`, height: `${PAGE_HEIGHT}px`, transformOrigin: "0 0", position: "absolute" });
  if (getComputedStyle(container).position === "static") container.style.position = "relative";
  container.style.overflow = "hidden";
  const fit = () => {
    const scale = Math.min(container.clientWidth / PAGE_WIDTH, container.clientHeight / PAGE_HEIGHT) || 1;
    frame.style.left = `${(container.clientWidth - PAGE_WIDTH * scale) / 2}px`;
    frame.style.top = `${(container.clientHeight - PAGE_HEIGHT * scale) / 2}px`;
    frame.style.transform = `scale(${scale})`;
  };
  fit();
  const observer = new ResizeObserver(() => (container.contains(frame) ? fit() : observer.disconnect()));
  observer.observe(container);
}

function sendTarget(view: WebView): void {
  view.frame.contentWindow?.postMessage({ presenterKit: "go", ...view.target, keys: view.keys }, "*");
}

function renderWebPage(container: HTMLElement, content: WebContent, clicks: number): void {
  let view = webViews.get(container);
  if (!view || view.deck !== content.deck || !container.contains(view.frame)) {
    container.innerHTML = "";
    const frame = document.createElement("iframe");
    frame.className = "web-deck";
    frame.title = content.title;
    frame.setAttribute("sandbox", "allow-scripts");
    // The app owns navigation: the deck must never take keys or clicks and
    // move on its own, out of step with the other window.
    frame.tabIndex = -1;
    frame.style.cssText = "width:100%;height:100%;border:0;display:block;pointer-events:none;background:#000";
    container.appendChild(frame);
    if (content.driver === "Keys") fitPage(container, frame);
    const opened: WebView = { deck: content.deck, keys: content.driver === "Keys", frame, target: { page: content.page, clicks }, reported: null };
    view = opened;
    webViews.set(container, opened);
    window.addEventListener("message", function onPosition(event: MessageEvent) {
      if (webViews.get(container) !== opened) return window.removeEventListener("message", onPosition);
      if (event.source !== frame.contentWindow || event.data?.presenterKit !== "at") return;
      const { page, clicks, total } = event.data as DeckPosition;
      Object.assign(frame.dataset, { page, clicks, total });
      if (page === opened.target.page && opened.reported !== `${page}/${total}`) {
        opened.reported = `${page}/${total}`;
        container.dispatchEvent(new CustomEvent("web-clicks", { detail: { page, clicks: total } }));
      }
    });
    // the deck only listens once its bridge has run: repeat the target
    // until it is where it should be
    const resend = setInterval(() => {
      if (webViews.get(container) !== opened) return clearInterval(resend);
      const { page, clicks, total } = frame.dataset;
      const arrived = Number(page) === opened.target.page && Number(clicks) === Math.min(opened.target.clicks, Number(total));
      if (!arrived) sendTarget(opened);
    }, 200);
    void deckUrl(content.deck).then((url) => {
      // a Slidev deck starts on its page; any other page keeps its own address
      frame.src = opened.keys ? url : `${url}#/${content.page}`;
    });
  } else {
    // keep the running deck, drop whatever else was added around it (badges)
    Array.from(container.children).forEach((child) => child !== view!.frame && child.remove());
    view.target = { page: content.page, clicks };
    sendTarget(view);
  }
}
