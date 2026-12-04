import { expect } from "@wdio/globals";

// Real files, given by path: a single-file Slidev export and a Beamer PDF
// with notes on the second screen. Screenshots land in E2E_SHOTS.
const HTML_DECK = process.env.E2E_HTML_DECK;
const BEAMER_PDF = process.env.E2E_BEAMER_PDF;
const SHOTS = process.env.E2E_SHOTS ?? "/tmp";

// App commands go through the speaker window (where the e2e bridge lives);
// the deck's own state is read in the projector window.
async function command(name, args = {}) {
  await browser.tauri.switchWindow("speaker");
  await browser.tauri.execute(({ core }, name, args) => core.invoke(name, args), name, args);
  await browser.tauri.switchWindow("audience");
}

async function slidevState() {
  // what the deck's bridge last reported to the app
  return browser.execute(() => {
    const data = document.querySelector("#stage iframe")?.dataset;
    return data?.page ? { page: Number(data.page), clicks: Number(data.clicks), total: Number(data.total) } : null;
  });
}

describe("live HTML deck", () => {
  before(function () {
    if (!HTML_DECK) this.skip();
  });

  it("follows the app's next/prev through Slidev pages and clicks", async () => {
    await browser.tauri.switchWindow("speaker");
    await browser.tauri.execute(({ core }, path) => core.invoke("open_presentation", { path, talkDurationSecs: 1800, qaDurationSecs: 600 }), HTML_DECK);

    await browser.tauri.switchWindow("audience");
    await browser.waitUntil(async () => (await slidevState())?.page === 1, { timeout: 30000, timeoutMsg: "the deck never reached page 1" });
    // page 1 has one click: wait for its report to reach the app
    await browser.waitUntil(async () => (await slidevState())?.total === 1, { timeout: 10000 });
    await browser.pause(300);
    await browser.saveScreenshot(`${SHOTS}/audience-page1.png`);

    // the deck is sandboxed: no way from it into the app's window
    expect(await browser.execute(() => {
      const frame = document.querySelector("#stage iframe");
      return { sandbox: frame.getAttribute("sandbox"), reachable: frame.contentDocument !== null };
    })).toEqual({ sandbox: "allow-scripts", reachable: false });

    await command("next_slide");
    await browser.waitUntil(async () => (await slidevState())?.clicks === 1, { timeout: 10000, timeoutMsg: "next did not take page 1's click" });
    expect((await slidevState()).page).toBe(1);

    await command("next_slide");
    await browser.waitUntil(async () => (await slidevState())?.page === 2, { timeout: 10000, timeoutMsg: "next did not leave page 1 after its last click" });

    await command("prev_slide");
    await browser.waitUntil(async () => {
      const s = await slidevState();
      return s?.page === 1 && s?.clicks === 1;
    }, { timeout: 10000, timeoutMsg: "prev did not come back onto page 1's last click" });

    await browser.tauri.switchWindow("speaker");
    await browser.pause(1500);
    const notes = await browser.execute(() => document.getElementById("notes")?.textContent ?? "");
    expect(notes).toContain("00:00");
    expect((await browser.tauri.execute(({ core }) => core.invoke("get_deck_summary"))).length).toBe(42);
    await browser.saveScreenshot(`${SHOTS}/speaker-html.png`);
  });
});

describe("Beamer PDF with notes beside the slide", () => {
  before(function () {
    if (!BEAMER_PDF) this.skip();
  });

  it("shows only the slide in the room and the notes to the speaker", async () => {
    await browser.tauri.switchWindow("speaker");
    await browser.tauri.execute(({ core }, path) => core.invoke("open_presentation", { path, talkDurationSecs: 1800, qaDurationSecs: 600 }), BEAMER_PDF);
    await browser.tauri.execute(({ core }) => core.invoke("go_to_slide", { index: 1 }));
    await browser.pause(800);
    expect(await browser.execute(() => document.getElementById("notes")?.textContent ?? "")).toContain("Меня зовут Вадим");
    await browser.saveScreenshot(`${SHOTS}/speaker-beamer.png`);
    await browser.tauri.switchWindow("audience");
    await browser.saveScreenshot(`${SHOTS}/audience-beamer.png`);
  });
});

describe("track program", () => {
  it("edits a program and shows the next talk in the room", async () => {
    await browser.tauri.switchWindow("speaker");
    await browser.execute(() => localStorage.removeItem("presenter-kit.program"));
    await browser.refresh();
    await browser.tauri.switchWindow("speaker");

    await $("#program-button").click();
    await expect($(".program-empty")).toBeDisplayed();
    await browser.saveScreenshot(`${SHOTS}/program-empty.png`);

    for (const [title, speaker] of [
      ["Диск, которого нет", "Шиповский"],
      ["50 микросекунд на всё", "Горнушко"],
      ["Таска на запрос, акторы или FuturesUnordered", "Вадим Яровой"],
    ]) {
      await $("#program-add").click();
      const titles = await $$('.program-table input[aria-label^="Название доклада"]');
      await titles[titles.length - 1].setValue(title);
      const speakers = await $$('.program-table input[aria-label^="Докладчик"]');
      await speakers[speakers.length - 1].setValue(speaker);
    }
    await $("#program-track").setValue("Rust, большой зал");

    const starts = await browser.execute(() =>
      Array.from(document.querySelectorAll('.program-table input[type="time"]')).map((i) => i.value)
    );
    // the first talk starts at ten, each next one where the previous ends
    expect(starts[0]).toBe("10:00");
    expect([...starts].sort()).toEqual(starts);
    expect(new Set(starts).size).toBe(3);
    await browser.saveScreenshot(`${SHOTS}/program-filled.png`);

    // keyboard reorder: third talk up one
    const handles = await $$(".program-handle");
    await handles[2].click();
    await browser.keys("ArrowUp");
    const order = await browser.execute(() =>
      Array.from(document.querySelectorAll('.program-table input[aria-label^="Название доклада"]')).map((i) => i.value)
    );
    expect(order[1]).toBe("Таска на запрос, акторы или FuturesUnordered");

    await $("#interlude-button").click();
    await browser.tauri.switchWindow("audience");
    await browser.waitUntil(async () => (await $("#interlude")).getAttribute("class").then((c) => c.includes("is-shown")), { timeout: 5000 });
    expect(await $("#interlude-title").getText()).toBe("Диск, которого нет");
    await browser.pause(600);
    await browser.saveScreenshot(`${SHOTS}/audience-interlude.png`);

    await browser.tauri.switchWindow("speaker");
    await $("#interlude-button").click();
    await browser.tauri.switchWindow("audience");
    await browser.waitUntil(async () => !(await (await $("#splash")).getAttribute("class")).includes("is-shown"), { timeout: 5000 });
  });

  it("turns splash pictures and the program's card in the room", async () => {
    // a picture this run just made stands in for a sponsor's
    const picture = `${SHOTS}/audience-interlude.png`;
    await browser.tauri.switchWindow("speaker");
    await browser.execute((path) => localStorage.setItem("presenter-kit.splash", JSON.stringify({ images: [path], intervalSec: 3 })), picture);
    await browser.refresh();
    await $("#splash-button").click();
    await browser.waitUntil(async () => (await $$(".splash-tile img")).length === 1, { timeout: 5000 });
    await browser.saveScreenshot(`${SHOTS}/speaker-splash-panel.png`);
    await $("#splash-done").click();

    await $("#interlude-button").click();
    await browser.tauri.switchWindow("audience");
    await browser.waitUntil(async () => (await $("img.splash-frame")).isExisting().then(async (has) => has && (await $("img.splash-frame").getAttribute("class")).includes("is-shown")), { timeout: 5000 });
    await browser.saveScreenshot(`${SHOTS}/audience-splash-picture.png`);
    // after the interval the program's card takes over
    await browser.waitUntil(async () => (await $("#interlude").getAttribute("class")).includes("is-shown"), { timeout: 6000 });

    await browser.tauri.switchWindow("speaker");
    await $("#interlude-button").click();
    await browser.execute(() => localStorage.removeItem("presenter-kit.splash"));
  });

  it("finishes the questions from the timer and the room goes to the splash", async () => {
    await browser.tauri.switchWindow("speaker");
    await browser.tauri.execute(({ core }) => core.invoke("start_timer"));
    await browser.tauri.execute(({ core }) => core.invoke("start_qa"));
    await $("#timer-finish-button").waitForDisplayed({ timeout: 5000 });
    // a laptop-sized speaker window keeps every header control on one line
    await browser.setWindowSize(1100, 700);
    await browser.pause(300);
    await browser.saveScreenshot(`${SHOTS}/speaker-header-qa.png`);
    const heights = await browser.execute(() =>
      [...document.querySelectorAll(".header-actions button:not(.hidden)")].map((b) => b.getBoundingClientRect().height)
    );
    expect(Math.max(...heights) - Math.min(...heights)).toBeLessThan(4);
    const fits = await browser.execute(() => {
      const header = document.querySelector(".header");
      return header.scrollWidth <= header.clientWidth && document.getElementById("filename").getBoundingClientRect().width > 80;
    });
    expect(fits).toBe(true);

    await $("#timer-finish-button").click();
    await $("#timer-start-button").waitForDisplayed({ timeout: 5000 });
    await browser.tauri.switchWindow("audience");
    await browser.waitUntil(async () => (await $("#splash").getAttribute("class")).includes("is-shown"), { timeout: 5000 });
  });
});
