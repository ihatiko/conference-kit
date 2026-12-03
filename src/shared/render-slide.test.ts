import { describe, expect, it, vi } from "vitest";
import { DECK_BRIDGE, renderSlideInto, withDeckBridge } from "./render-slide";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(() => new Promise(() => {})) }));
import type { SlideLike } from "./types";

describe("renderSlideInto", () => {
  it("renders an Image slide as an <img> with a data URI", () => {
    const container = document.createElement("div");
    const slide: SlideLike = {
      content: { kind: "Image", base64_png: "AAAA" },
      notes: null,
      is_probably_notes_export: false,
      overlays: [],
    };

    renderSlideInto(container, slide);

    const img = container.querySelector("img");
    expect(img).not.toBeNull();
    expect(img?.src).toBe("data:image/png;base64,AAAA");
  });

  it("renders the frame at frameIndex for an ImageFrames slide, not always the first one", () => {
    const container = document.createElement("div");
    const slide: SlideLike = {
      content: { kind: "ImageFrames", base64_pngs: ["frame0", "frame1"] },
      notes: null,
      is_probably_notes_export: false,
      overlays: [],
    };

    renderSlideInto(container, slide, 1);

    const img = container.querySelector("img");
    expect(img?.src).toContain("base64,frame1");
  });

  it("defaults to frame 0 for an ImageFrames slide when frameIndex is omitted", () => {
    const container = document.createElement("div");
    const slide: SlideLike = {
      content: { kind: "ImageFrames", base64_pngs: ["frame0", "frame1"] },
      notes: null,
      is_probably_notes_export: false,
      overlays: [],
    };

    renderSlideInto(container, slide);

    const img = container.querySelector("img");
    expect(img?.src).toContain("base64,frame0");
  });

  it("clamps an out-of-range frameIndex to the last available frame", () => {
    const container = document.createElement("div");
    const slide: SlideLike = {
      content: { kind: "ImageFrames", base64_pngs: ["frame0", "frame1"] },
      notes: null,
      is_probably_notes_export: false,
      overlays: [],
    };

    renderSlideInto(container, slide, 99);

    const img = container.querySelector("img");
    expect(img?.src).toContain("base64,frame1");
  });

  it("renders an Html slide by setting sandboxed HTML content", () => {
    const container = document.createElement("div");
    const slide: SlideLike = {
      content: { kind: "Html", markup: "<p>hello</p>" },
      notes: null,
      is_probably_notes_export: false,
      overlays: [],
    };

    renderSlideInto(container, slide);

    expect(container.innerHTML).toContain("<p>hello</p>");
  });

  it("keeps web links in slide markup and drops script ones", () => {
    const container = document.createElement("div");
    renderSlideInto(container, {
      content: {
        kind: "Html",
        markup: '<a id="web" href="https://example.com">w</a><a id="js" href=" javascript:alert(1)">j</a>',
      },
      notes: null,
      is_probably_notes_export: false,
      overlays: [],
    });

    expect(container.querySelector("#web")?.getAttribute("href")).toBe("https://example.com");
    expect(container.querySelector("#js")?.hasAttribute("href")).toBe(false);
  });

  it("puts the deck bridge first in the deck's head, before its own scripts", () => {
    const html = withDeckBridge('<html><head><script src="deck.js"></script></head></html>');
    expect(html.indexOf(DECK_BRIDGE)).toBeGreaterThan(0);
    expect(html.indexOf(DECK_BRIDGE)).toBeLessThan(html.indexOf("deck.js"));
  });

  it("clears the container when given null", () => {
    const container = document.createElement("div");
    container.innerHTML = "<p>stale</p>";

    renderSlideInto(container, null);

    expect(container.innerHTML).toBe("");
  });

  it("reveals elements an entrance animation left hidden, waiting for a click that never comes", () => {
    const container = document.createElement("div");
    const slide: SlideLike = {
      content: {
        kind: "Html",
        markup:
          '<style>.shape[data-timing-initial=hidden]{visibility:hidden;opacity:0}</style>' +
          '<div class="shape" data-timing-initial="hidden">bullet one</div><p style="opacity: 0">see-through on purpose</p>',
      },
      notes: null,
      is_probably_notes_export: false,
      overlays: [],
    };

    renderSlideInto(container, slide);

    expect(container.querySelector(".shape")?.hasAttribute("data-timing-initial")).toBe(false);
    expect(container.querySelector("p")?.style.opacity).toBe("0");
  });

  it("composites a Video overlay as an absolutely-positioned <video> on top of the slide", () => {
    const container = document.createElement("div");
    const slide: SlideLike = {
      content: { kind: "Html", markup: "<p>slide text</p>" },
      notes: null,
      is_probably_notes_export: false,
      overlays: [
        {
          x_px: 10,
          y_px: 20,
          width_px: 300,
          height_px: 150,
          content: { kind: "Video", mime: "video/mp4", base64_data: "AAAA" },
        },
      ],
    };

    renderSlideInto(container, slide);

    const video = container.querySelector("video");
    expect(video).not.toBeNull();
    expect(video?.style.position).toBe("absolute");
    expect(video?.style.left).toBe("10px");
    expect(video?.style.top).toBe("20px");
    expect(video?.style.width).toBe("300px");
    expect(video?.style.height).toBe("150px");
    const source = video?.querySelector("source");
    expect(source?.src).toBe("data:video/mp4;base64,AAAA");
  });

  it("composites a Chart overlay as an absolutely-positioned <img> on top of the slide", () => {
    const container = document.createElement("div");
    const slide: SlideLike = {
      content: { kind: "Html", markup: "<p>slide text</p>" },
      notes: null,
      is_probably_notes_export: false,
      overlays: [
        {
          x_px: 5,
          y_px: 5,
          width_px: 200,
          height_px: 100,
          content: { kind: "Chart", base64_png: "BBBB" },
        },
      ],
    };

    renderSlideInto(container, slide);

    const images = container.querySelectorAll("img");
    expect(images.length).toBe(1);
    expect(images[0].src).toBe("data:image/png;base64,BBBB");
    expect(images[0].style.position).toBe("absolute");
  });

  const webPage = (page: number): SlideLike => ({
    content: { kind: "Web", deck: 1, page, title: `Page ${page}`, clicks: 0, driver: "Slidev" },
    notes: null,
    is_probably_notes_export: false,
    overlays: [],
  });

  it("keeps one running copy of a live deck per container across slide changes", () => {
    const container = document.createElement("div");

    renderSlideInto(container, webPage(1));
    const frame = container.querySelector("iframe");
    container.appendChild(document.createElement("span")); // e.g. a number badge
    renderSlideInto(container, webPage(2), 1);

    expect(frame).not.toBeNull();
    expect(container.querySelector("iframe")).toBe(frame);
    expect(container.children).toHaveLength(1);
    expect(frame?.tabIndex).toBe(-1);
  });

  it("draws a live page as a title card where it is not live", () => {
    const container = document.createElement("div");

    renderSlideInto(container, webPage(3), 0, false);

    expect(container.querySelector("iframe")).toBeNull();
    expect(container.textContent).toBe("Page 3");
  });

  it("drops the running deck when the container switches to another kind of slide", () => {
    const container = document.createElement("div");
    renderSlideInto(container, webPage(1));

    renderSlideInto(container, { ...webPage(1), content: { kind: "Image", base64_png: "AAAA" } });
    renderSlideInto(container, webPage(1));

    expect(container.querySelectorAll("iframe")).toHaveLength(1);
    expect(container.querySelector("img")).toBeNull();
  });
});
