import type { Overlay, SlideLike } from "./types";

export function renderSlideInto(container: HTMLElement, slide: SlideLike | null): void {
  container.innerHTML = "";
  if (!slide) return;

  let scale = 1;
  let offsetX = 0;
  let offsetY = 0;

  if (slide.content.kind === "Image") {
    const img = document.createElement("img");
    img.src = `data:image/png;base64,${slide.content.base64_png}`;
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
    ({ scale, offsetX, offsetY } = scalePptxMarkupToFit(container));
  }

  // Overlays (Task 7/8) composite real video and redrawn charts on top of
  // pptx2html-core's static layout at the pixel position their source shape
  // occupied. Those positions are in the pptx's native pixel space, so they
  // need the same scale/offset scalePptxMarkupToFit applied to the slide
  // canvas above (a no-op scale=1/offset=0 for Image slides, which have no
  // native-canvas mismatch). The container needs `position: relative` as
  // the positioning context for the overlay's `position: absolute`.
  if (slide.overlays.length > 0) {
    container.style.position = "relative";
    for (const overlay of slide.overlays) {
      container.appendChild(renderOverlay(overlay, scale, offsetX, offsetY));
    }
  }
}

// pptx2html-core renders each slide onto a fixed-pixel canvas (`.slide-shell`,
// explicit inline width/height) designed for a full-page multi-slide gallery.
// Embedding one slide into an arbitrarily-sized box (a speaker preview, a
// thumbnail, the audience stage) without rescaling crops it instead of
// fitting it — CSS alone can't shrink a fixed-px absolutely-positioned tree
// to an unknown target size, so this measures the native canvas and scales
// it in JS. Returns what renderOverlay needs to keep overlays aligned with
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

function renderOverlay(overlay: Overlay, scale: number, offsetX: number, offsetY: number): HTMLElement {
  let el: HTMLElement;

  if (overlay.content.kind === "Video") {
    const video = document.createElement("video");
    video.controls = true;
    const source = document.createElement("source");
    source.src = `data:${overlay.content.mime};base64,${overlay.content.base64_data}`;
    source.type = overlay.content.mime;
    video.appendChild(source);
    el = video;
  } else {
    const img = document.createElement("img");
    img.src = `data:image/png;base64,${overlay.content.base64_png}`;
    el = img;
  }

  el.style.position = "absolute";
  el.style.left = `${overlay.x_px * scale + offsetX}px`;
  el.style.top = `${overlay.y_px * scale + offsetY}px`;
  el.style.width = `${overlay.width_px * scale}px`;
  el.style.height = `${overlay.height_px * scale}px`;
  return el;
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
