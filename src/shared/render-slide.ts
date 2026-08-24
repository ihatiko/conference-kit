import type { Overlay, SlideLike } from "./types";

export function renderSlideInto(container: HTMLElement, slide: SlideLike | null): void {
  container.innerHTML = "";
  if (!slide) return;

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
  }

  // Overlays (Task 7/8) composite real video and redrawn charts on top of
  // pptx2html-core's static layout at the pixel position their source shape
  // occupied — the container needs `position: relative` as the positioning
  // context for the overlay's `position: absolute`.
  if (slide.overlays.length > 0) {
    container.style.position = "relative";
    for (const overlay of slide.overlays) {
      container.appendChild(renderOverlay(overlay));
    }
  }
}

function renderOverlay(overlay: Overlay): HTMLElement {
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
  el.style.left = `${overlay.x_px}px`;
  el.style.top = `${overlay.y_px}px`;
  el.style.width = `${overlay.width_px}px`;
  el.style.height = `${overlay.height_px}px`;
  return el;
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
