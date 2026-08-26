import { expect } from "@wdio/globals";

const FIXTURE_PDF =
  "/Users/v.morozov/projects/conference-kit/.superpowers/sdd/2026-08-24-presenter-view/real-fixtures/5. Никашкин.pdf";

describe("open_presentation", () => {
  it("does not block dispatch of other commands while rendering a real multi-page PDF", async () => {
    // The app has no "main" window — the Open button lives in "speaker".
    await browser.tauri.switchWindow("speaker");
    await browser.setTimeout({ script: 60000 });

    // A setInterval-based tick counter was tried first and rejected: WebKit
    // throttles background-page macrotask timers independent of actual
    // main-thread contention, so it read near-identical low tick counts for
    // both the buggy (sync fn) and fixed (spawn_blocking) command — it
    // "passed" without actually testing anything (verified by deliberately
    // reintroducing the bug and re-running: the test still passed).
    //
    // This instead measures whether a *second*, unrelated invoke() sent
    // immediately after the first gets stuck behind it. Every Tauri command
    // — whatever the command — is dispatched through the same host bridge;
    // a plain synchronous command runs inline on that dispatch path (the
    // real bug), so a sibling call queued right behind it would be delayed
    // by the same amount. An async/spawn_blocking command releases that
    // path immediately, so the sibling call settles in milliseconds
    // regardless of how long the first one takes. This also sidesteps a
    // second, real confound: WebDriver sessions process commands
    // sequentially, so two separate browser.execute() round-trips can't
    // measure concurrency at all — both invokes here happen inside one script.
    const result = await browser.tauri.execute(({ core }, path) => {
      const start = Date.now();
      const slowDone = core.invoke("open_presentation", { path, talkDurationSecs: 1200, qaDurationSecs: 300 }).then(
        () => ({ ok: true }),
        (error) => ({ ok: false, error: String(error) })
      );
      const pingStart = Date.now();
      const pingDone = core.invoke("get_deck_summary").catch(() => null);
      return pingDone.then((pingResult) => {
        const pingElapsedMs = Date.now() - pingStart;
        return slowDone.then((slowResult) => ({
          ...slowResult,
          pingElapsedMs,
          totalElapsedMs: Date.now() - start,
        }));
      });
    }, FIXTURE_PDF);

    console.log("DIAG result:", JSON.stringify(result));
    expect(result.ok).toBe(true);
    // Regression guard for the real bug: open_presentation used to be a
    // plain `fn`, so it ran inline on the command-dispatch path and blocked
    // every other command behind it. Confirmed by deliberately reverting to
    // that version and re-running this test against the real compiled
    // binary: pingElapsedMs matched totalElapsedMs almost exactly (both
    // ~1.1s) instead of settling in milliseconds.
    expect(result.pingElapsedMs).toBeLessThan(result.totalElapsedMs / 2);

    const slideCounter = await browser.execute(
      () => document.getElementById("slide-counter")?.textContent
    );
    expect(slideCounter).toContain("68");

    const summary = await browser.tauri.execute(({ core }) => core.invoke("get_deck_summary"));
    expect(Array.isArray(summary)).toBe(true);
    expect(summary.length).toBe(68);
  });
});
