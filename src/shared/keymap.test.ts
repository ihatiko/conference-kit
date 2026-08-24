import { describe, expect, it } from "vitest";
import { keyToAction } from "./keymap";

describe("keyToAction", () => {
  it.each(["ArrowRight", "ArrowDown", "PageDown", " "])(
    "maps %s to next",
    (key) => expect(keyToAction(key)).toBe("next")
  );

  it.each(["ArrowLeft", "ArrowUp", "PageUp"])(
    "maps %s to prev",
    (key) => expect(keyToAction(key)).toBe("prev")
  );

  it("returns null for keys that are not navigation keys", () => {
    expect(keyToAction("a")).toBeNull();
    expect(keyToAction("Escape")).toBeNull();
  });
});
