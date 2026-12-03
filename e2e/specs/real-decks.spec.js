import { expect } from "@wdio/globals";
import { readdirSync } from "node:fs";
import { join } from "node:path";

// Opens every talk in E2E_DECKS (a folder of real decks, which live outside
// the repository), steps through a few slides and photographs both windows
// into E2E_SHOTS for a look by eye.
const DECKS = process.env.E2E_DECKS;
const SHOTS = process.env.E2E_SHOTS ?? "/tmp";

async function speaker(fn, ...args) {
  await browser.tauri.switchWindow("speaker");
  return browser.tauri.execute(fn, ...args);
}

describe("real decks", () => {
  before(function () {
    if (!DECKS) this.skip();
  });

  const files = DECKS ? readdirSync(DECKS).filter((f) => /\.(key|pdf|pptx|html?)$/i.test(f)).sort() : [];
  files.forEach((file, n) => {
    it(`opens and steps through ${file}`, async () => {
      await speaker(({ core }, path) => core.invoke("open_presentation", { path, talkDurationSecs: 1800, qaDurationSecs: 600 }), join(DECKS, file));
      const count = (await speaker(({ core }) => core.invoke("get_deck_summary"))).length;
      expect(count).toBeGreaterThan(0);

      const web = /\.html?$/i.test(file);
      // a live page needs time to unpack and start before it takes keys
      await browser.pause(web ? 4000 : 800);
      await browser.tauri.switchWindow("audience");
      await browser.saveScreenshot(`${SHOTS}/${n}-a-audience-start.png`);

      for (let i = 0; i < 3; i++) await speaker(({ core }) => core.invoke("next_slide"));
      await browser.pause(web ? 2500 : 800);
      await browser.saveScreenshot(`${SHOTS}/${n}-b-speaker-after-3.png`);
      await browser.tauri.switchWindow("audience");
      await browser.saveScreenshot(`${SHOTS}/${n}-c-audience-after-3.png`);
    });
  });
});
