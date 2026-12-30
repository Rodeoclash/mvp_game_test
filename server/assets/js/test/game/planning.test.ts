import { describe, expect, test } from "vitest";
import {
  buildTimeline,
  type Controls,
  IDLE,
  resizeRadius,
  type TickKind,
  takeTurn,
  tickKind,
} from "../../src/game/planning";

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

test.each<[TickKind, Partial<Controls>, boolean]>([
  ["moving", { forward: 1 }, true],
  ["moving", { strafe: -1 }, false],
  ["waiting", { wait: true }, true],
  ["turning", {}, true],
  ["airborne", { jump: true }, true],
  ["airborne", {}, false],
])("a tick is %s with %o, grounded %s", (kind, keys, grounded) => {
  expect(tickKind({ ...IDLE, ...keys }, grounded)).toBe(kind);
});

describe("buildTimeline", () => {
  test("joins runs and ends with the unspent time", () => {
    const kinds: TickKind[] = ["moving", "moving", "waiting", "moving"];
    const bursts = Array(4).fill(false);
    const spending = { kinds, bursts, burstLeft: 0, hasZone: false };
    expect(buildTimeline(spending, 10)).toEqual([
      { kind: "moving", ticks: 2, isBurst: false },
      { kind: "waiting", ticks: 1, isBurst: false },
      { kind: "moving", ticks: 1, isBurst: false },
      { kind: "unspent", ticks: 6, isBurst: false },
    ]);
  });

  test("tells burst ticks apart, those spent and those left", () => {
    const kinds: TickKind[] = ["moving", "moving", "waiting", "moving"];
    const bursts = [true, true, false, true];
    const spending = { kinds, bursts, burstLeft: 2, hasZone: false };
    expect(buildTimeline(spending, 10)).toEqual([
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
      hasZone: false,
    };
    expect(buildTimeline(spending, 10)).toEqual([
      { kind: "moving", ticks: 1, isBurst: false },
      { kind: "unspent", ticks: 9, isBurst: true },
    ]);
  });

  test("a zone gets all that is left", () => {
    const spending = {
      kinds: ["moving" as const],
      bursts: [true],
      burstLeft: 5,
      hasZone: true,
    };
    expect(buildTimeline(spending, 10)).toEqual([
      { kind: "moving", ticks: 1, isBurst: true },
      { kind: "zone", ticks: 9, isBurst: false },
    ]);
  });

  test("a full slice has no unspent segment", () => {
    const spending = {
      kinds: ["waiting" as const, "waiting" as const],
      bursts: [false, false],
      burstLeft: 5,
      hasZone: true,
    };
    expect(buildTimeline(spending, 2)).toEqual([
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
