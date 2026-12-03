import { describe, expect, it } from "vitest";
import {
  addTalk,
  EMPTY_PROGRAM,
  loadStoredProgram,
  moveTalk,
  nextTalkIndex,
  overlaps,
  parseProgram,
  ProgramFileError,
  storeProgram,
  talkEnd,
  type Program,
} from "./program";

const defaults = { talkMin: 40, qaMin: 10 };

function program(...starts: string[]): Program {
  return {
    track: "Rust",
    talks: starts.map((start, i) => ({ id: `t${i}`, start, title: `Talk ${i}`, speaker: "", path: null, ...defaults })),
  };
}

describe("program", () => {
  it("starts the first talk at ten and each next one when the last ends", () => {
    const one = addTalk(EMPTY_PROGRAM, defaults, "a");
    const two = addTalk(one, { talkMin: 20, qaMin: 5 }, "b");

    expect(two.talks.map((t) => [t.start, t.talkMin, t.qaMin])).toEqual([
      ["10:00", 40, 10],
      ["10:50", 20, 5],
    ]);
  });

  it("ends a talk past midnight on the next day's clock", () => {
    expect(talkEnd({ ...program("23:30").talks[0], talkMin: 40, qaMin: 10 })).toBe("00:20");
  });

  it("reorders talks without touching their times", () => {
    const moved = moveTalk(program("10:00", "11:00", "12:00"), 2, 0);

    expect(moved.talks.map((t) => [t.id, t.start])).toEqual([
      ["t2", "12:00"],
      ["t0", "10:00"],
      ["t1", "11:00"],
    ]);
  });

  it("ignores a move out of range", () => {
    const p = program("10:00");
    expect(moveTalk(p, 0, 5)).toBe(p);
  });

  it("flags talks that start before the previous one ends", () => {
    expect(overlaps(program("10:00", "10:30", "11:20", "12:10"))).toEqual([1]);
  });

  it("picks the first talk before any started, then the one after the current", () => {
    const p = program("10:00", "11:00");
    expect([nextTalkIndex(p, null), nextTalkIndex(p, 0), nextTalkIndex(p, 1)]).toEqual([0, 1, null]);
  });

  it("reads back a saved program", () => {
    const p = { ...program("09:30"), talks: [{ ...program("09:30").talks[0], path: "/talks/a.key" }] };
    expect(parseProgram(JSON.stringify(p))).toEqual(p);
  });

  it.each([
    ["not json", "{"],
    ["no talks", JSON.stringify({ track: "x" })],
    ["bad time", JSON.stringify({ ...program("25:00") })],
    ["negative minutes", JSON.stringify({ track: "x", talks: [{ ...program("10:00").talks[0], qaMin: -1 }] })],
    ["a talk that is not an object", JSON.stringify({ track: "x", talks: [3] })],
  ])("refuses a broken file: %s", (_, text) => {
    expect(() => parseProgram(text)).toThrow(ProgramFileError);
  });

  it("survives a restart through local storage, and a broken copy there", () => {
    storeProgram(program("10:00"));
    expect(loadStoredProgram()).toEqual(program("10:00"));

    localStorage.setItem("presenter-kit.program", "garbage");
    expect(loadStoredProgram()).toEqual(EMPTY_PROGRAM);
  });
});
