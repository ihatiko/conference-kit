import { JSDOM } from "jsdom";

// Node 22+'s native `globalThis.localStorage` (Web Storage API) shadows
// vitest-environment-jsdom's jsdom-backed one and has no working
// setItem/clear without a --localstorage-file path (confirmed: jsdom's own
// Storage works fine in isolation, it's specifically Node's native global
// winning the name inside the vitest worker). Point globalThis.localStorage
// at a real jsdom Storage instance instead of Node's broken native one.
const { window } = new JSDOM("", { url: "http://localhost" });
Object.defineProperty(globalThis, "localStorage", {
  value: window.localStorage,
  configurable: true,
  writable: true,
});
