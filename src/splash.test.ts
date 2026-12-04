import { describe, expect, it } from "vitest";
import { clampInterval, fileName, nextFrame, parseSplashSettings } from "./splash";

describe("splash settings", () => {
  it("falls back to defaults for nothing or garbage", () => {
    expect(parseSplashSettings(null)).toEqual({ images: [], intervalSec: 10 });
    expect(parseSplashSettings("{not json")).toEqual({ images: [], intervalSec: 10 });
    expect(parseSplashSettings('{"images": "a.png", "intervalSec": "5"}')).toEqual({ images: [], intervalSec: 10 });
  });

  it("keeps string paths in order and clamps the interval", () => {
    const raw = JSON.stringify({ images: ["/a.png", 3, "/b.jpg"], intervalSec: 1 });
    expect(parseSplashSettings(raw)).toEqual({ images: ["/a.png", "/b.jpg"], intervalSec: 3 });
    expect(clampInterval(10_000)).toBe(600);
    expect(clampInterval(7.4)).toBe(7);
    expect(clampInterval(Number.NaN)).toBe(10);
  });
});

describe("splash rotation", () => {
  it("goes round the frames", () => {
    expect(nextFrame(0, 3)).toBe(1);
    expect(nextFrame(2, 3)).toBe(0);
    expect(nextFrame(0, 1)).toBe(0);
    expect(nextFrame(0, 0)).toBe(0);
  });

  it("names a file by its last path part", () => {
    expect(fileName("/Users/x/Спонсоры/logo.png")).toBe("logo.png");
  });
});
