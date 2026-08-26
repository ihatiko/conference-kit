import { beforeEach } from "vitest";

const store: Record<string, string> = {};

const mockLocalStorage: Storage = {
  getItem: (key: string) => store[key] ?? null,
  setItem: (key: string, value: string) => {
    store[key] = value;
  },
  removeItem: (key: string) => {
    delete store[key];
  },
  clear: () => {
    Object.keys(store).forEach(key => delete store[key]);
  },
  key: (index: number) => Object.keys(store)[index] ?? null,
  length: Object.keys(store).length,
};

Object.defineProperty(window, "localStorage", {
  value: mockLocalStorage,
  writable: true,
});

beforeEach(() => {
  store;
});
