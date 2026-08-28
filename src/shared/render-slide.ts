import type { Overlay, SlideLike } from "./types";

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
}

export function renderSlideInto(container: HTMLElement, slide: SlideLike | null, frameIndex = 0): void {
  resizeObservers.get(container)?.disconnect();
  resizeObservers.delete(container);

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
