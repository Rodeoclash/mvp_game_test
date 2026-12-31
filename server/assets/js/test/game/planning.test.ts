import { describe, expect, test } from "vitest";
import {
  buildTimeline,
  frameKind,
  resizeRadius,
  type TickKind,
  takeTurn,
  type ZoneState,
} from "../../src/game/planning";
import { type Frame, IDLE_FRAME } from "../../src/wire";

describe("takeTurn", () => {
  test("spends a turn under the cap at once and keeps the fraction", () => {
    const [turn, rest] = takeTurn({ yaw: 100.5, pitch: -20.25 }, 600);
    expect(turn).toEqual({ yaw: 100, pitch: -20 });
    expect(rest).toEqual({ yaw: 0.5, pitch: -0.25 });
  });

  test("a flick takes as many ticks as the cap demands", () => {
    let pending = { yaw: -9000, pitch: 0 };
    const spent: number[] = [];
    while (pending.yaw !== 0) {
      const [turn, rest] = takeTurn(pending, 600);
      spent.push(turn.yaw);
      pending = rest;
    }
    expect(spent).toEqual(Array(15).fill(-600));
  });

  test("clamps the length of a diagonal, not each axis", () => {
    const [turn, rest] = takeTurn({ yaw: 3000, pitch: 4000 }, 600);
    expect(turn).toEqual({ yaw: 360, pitch: 480 });
    expect(rest).toEqual({ yaw: 2640, pitch: 3520 });
  });

  test("never exceeds the cap or loses any of the turn", () => {
    for (let degrees = 0; degrees < 360; degrees++) {
      const angle = (degrees * Math.PI) / 180;
      const pending = {
        yaw: 5000 * Math.cos(angle),
        pitch: 5000 * Math.sin(angle),
      };
      const [turn, rest] = takeTurn(pending, 601);
      expect(turn.yaw ** 2 + turn.pitch ** 2).toBeLessThanOrEqual(601 ** 2);
      expect(turn.yaw + rest.yaw).toBeCloseTo(pending.yaw);
      expect(turn.pitch + rest.pitch).toBeCloseTo(pending.pitch);
    }
  });
});

test.each<[TickKind, Partial<Frame>, boolean]>([
  ["moving", { forward: 1, yaw: 5 }, true],
  ["moving", { strafe: -1 }, false],
  ["waiting", {}, true],
  ["turning", { pitch: -1 }, true],
  ["airborne", { jump: true }, true],
  ["airborne", { yaw: 5 }, false],
  ["throwing", { throws: true, yaw: 5 }, true],
])("a tick is %s with %o, grounded %s", (kind, frame, grounded) => {
  expect(frameKind({ ...IDLE_FRAME, ...frame }, grounded)).toBe(kind);
});

describe("buildTimeline", () => {
  test("joins runs and ends with the unspent time", () => {
    const kinds: TickKind[] = ["moving", "moving", "waiting", "moving"];
    const bursts = Array(4).fill(false);
    const spending = {
      kinds,
      bursts,
      burstLeft: 0,
      zones: [],
      armsIn: null,
    };
    const rest = { zone: "none" as const, isBurst: false };
    expect(buildTimeline(spending, 10)).toEqual([
      { kind: "moving", ticks: 2, ...rest },
      { kind: "waiting", ticks: 1, ...rest },
      { kind: "moving", ticks: 1, ...rest },
      { kind: "unspent", ticks: 6, ...rest },
    ]);
  });

  test("tells burst ticks apart, those spent and those left", () => {
    const kinds: TickKind[] = ["moving", "moving", "waiting", "moving"];
    const bursts = [true, true, false, true];
    const spending = {
      kinds,
      bursts,
      burstLeft: 2,
      zones: [],
      armsIn: null,
    };
    expect(buildTimeline(spending, 10)).toMatchObject([
      { kind: "moving", ticks: 2, isBurst: true },
      { kind: "waiting", ticks: 1, isBurst: false },
      { kind: "moving", ticks: 1, isBurst: true },
      { kind: "unspent", ticks: 2, isBurst: true },
      { kind: "unspent", ticks: 4, isBurst: false },
    ]);
  });

  test("shows no more burst than there is time for", () => {
    const spending = {
      kinds: ["moving" as const],
      bursts: [false],
      burstLeft: 12,
      zones: [],
      armsIn: null,
    };
    expect(buildTimeline(spending, 10)).toMatchObject([
      { kind: "moving", ticks: 1, isBurst: false },
      { kind: "unspent", ticks: 9, isBurst: true },
    ]);
  });

  test("tells apart when a zone is up, and when it is armed", () => {
    const kinds: TickKind[] = ["moving", "moving", "waiting", "waiting"];
    const bursts = Array(4).fill(false);
    const timeline = (zones: ZoneState[], armsIn: number | null) =>
      buildTimeline({ kinds, bursts, burstLeft: 0, zones, armsIn }, 10).map(
        ({ kind, ticks, zone }) => [kind, ticks, zone],
      );
    expect(timeline(["none", "none", "none", "none"], 2)).toEqual([
      ["moving", 2, "none"],
      ["waiting", 2, "none"],
      ["unspent", 2, "arming"],
      ["unspent", 4, "armed"],
    ]);
    expect(timeline(["armed", "none", "none", "none"], null)).toEqual([
      ["moving", 1, "armed"],
      ["moving", 1, "none"],
      ["waiting", 2, "none"],
      ["unspent", 6, "none"],
    ]);
    // One that holds, and one that is not armed before the end.
    expect(timeline(["none", "none", "arming", "armed"], 0)).toEqual([
      ["moving", 2, "none"],
      ["waiting", 1, "arming"],
      ["waiting", 1, "armed"],
      ["unspent", 6, "armed"],
    ]);
    expect(timeline(["none", "none", "none", "none"], 6).at(-1)).toEqual([
      "unspent",
      6,
      "arming",
    ]);
  });

  test("a full slice has no unspent segment", () => {
    const spending = {
      kinds: ["waiting" as const, "waiting" as const],
      bursts: [false, false],
      burstLeft: 5,
      zones: [],
      armsIn: null,
    };
    expect(buildTimeline(spending, 2)).toMatchObject([
      { kind: "waiting", ticks: 2, isBurst: false },
    ]);
  });
});

test("the wheel resizes a zone in steps, up to its limits", () => {
  const limits = { minRadius: 0.5, maxRadius: 4, resizeStep: 0.3 };
  expect(resizeRadius(1, 1, limits)).toBeCloseTo(1.3);
  expect(resizeRadius(1, -1, limits)).toBeCloseTo(0.7);
  expect(resizeRadius(3.9, 1, limits)).toBe(4);
  expect(resizeRadius(0.6, -1, limits)).toBe(0.5);
});
