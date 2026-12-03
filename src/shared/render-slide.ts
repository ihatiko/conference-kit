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

// ---- Live HTML decks (Slidev) ----------------------------------------------
// Spec: docs/superpowers/specs/2026-12-03-html-decks-design.md

type WebContent = Extract<SlideContent, { kind: "Web" }>;

interface SlidevNav {
  go(page: number, clicks?: number): unknown;
  currentSlideNo: number;
  clicks: number;
  clicksTotal: number;
}

interface WebView {
  deck: number;
  frame: HTMLIFrameElement;
  target: { page: number; clicks: number };
  reported: string | null;
}

// One persistent iframe per place a live deck is shown: changing slides
// navigates inside the running deck instead of reloading 9 MB of app.
const webViews = new WeakMap<HTMLElement, WebView>();

let deckDocument: { deck: number; url: Promise<string> } | null = null;

// The deck's HTML is fetched once per opened deck and per window, and shown
// from a Blob URL: a blob document shares this window's origin, so the app
// can reach Slidev's navigation inside it.
function deckUrl(deck: number): Promise<string> {
  if (deckDocument?.deck !== deck) {
    void deckDocument?.url.then(URL.revokeObjectURL);
    const url = invoke<ArrayBuffer>("web_deck_html").then((bytes) =>
      URL.createObjectURL(new Blob([bytes], { type: "text/html" })),
    );
    deckDocument = { deck, url };
  }
  return deckDocument.url;
}

function renderWebPage(container: HTMLElement, content: WebContent, clicks: number): void {
  let view = webViews.get(container);
  if (!view || view.deck !== content.deck || !container.contains(view.frame)) {
    container.innerHTML = "";
    const frame = document.createElement("iframe");
    frame.className = "web-deck";
    frame.title = content.title;
    // The app owns navigation: Slidev must never take keys or clicks and
    // move on its own, out of step with the other window.
    frame.tabIndex = -1;
    frame.style.cssText = "width:100%;height:100%;border:0;display:block;pointer-events:none;background:#000";
    container.appendChild(frame);
    view = { deck: content.deck, frame, target: { page: content.page, clicks }, reported: null };
    webViews.set(container, view);
    const opened = view;
    void deckUrl(content.deck).then((url) => {
      frame.src = `${url}#/${content.page}`;
      followTarget(container, opened);
    });
  } else {
    // keep the running deck, drop whatever else was added around it (badges)
    Array.from(container.children).forEach((child) => child !== view!.frame && child.remove());
    view.target = { page: content.page, clicks };
  }
}

function slidevNav(frame: HTMLIFrameElement): SlidevNav | null {
  const root = frame.contentDocument?.querySelector("#app") as (Element & { __vue_app__?: any }) | null;
  return root?.__vue_app__?._context?.provides?.["$$slidev-context"]?.nav ?? null;
}

// Moves the deck to the view's latest target whenever it is not there, and
// tells the container how many clicks the shown page has — again whenever
// that changes, since a page's clicks register while it mounts.
function followTarget(container: HTMLElement, view: WebView): void {
  const tick = () => {
    if (webViews.get(container) !== view) return; // replaced or disposed
    const nav = slidevNav(view.frame);
    if (nav) {
      const { page, clicks } = view.target;
      // Slidev clamps clicks to the page's total; asking for more must not
      // re-navigate forever
      const wanted = Math.min(clicks, nav.clicksTotal);
      if (nav.currentSlideNo !== page || nav.clicks !== wanted) {
        nav.go(page, wanted);
      } else if (view.reported !== `${page}/${nav.clicksTotal}`) {
        view.reported = `${page}/${nav.clicksTotal}`;
        container.dispatchEvent(new CustomEvent("web-clicks", { detail: { page, clicks: nav.clicksTotal } }));
      }
    }
    setTimeout(tick, 50);
  };
  tick();
}
