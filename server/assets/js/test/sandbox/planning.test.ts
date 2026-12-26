import { describe, expect, test } from "vitest";
import {
  buildFrame,
  buildTimeline,
  type Controls,
  type TickKind,
  takeTurn,
  tickKind,
} from "../../src/sandbox/planning";

const IDLE: Controls = { forward: 0, strafe: 0, jump: false, wait: false };
const NO_TURN = { yaw: 0, pitch: 0 };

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

  test("a cap beyond what a frame can hold does not overflow it", () => {
    const [turn] = takeTurn({ yaw: 50_000, pitch: 0 }, 60_000);
    expect(turn.yaw).toBe(32_767);
  });
});

describe("buildFrame", () => {
  test("no input spends no time", () => {
    expect(buildFrame(IDLE, NO_TURN, false)).toBeNull();
  });

  test("carries the movement, jump and turn", () => {
    const controls = { forward: 1, strafe: -1, jump: true, wait: false };
    expect(buildFrame(controls, { yaw: 5, pitch: -6 }, false)).toEqual({
      forward: 1,
      strafe: -1,
      jump: true,
      yaw: 5,
      pitch: -6,
    });
  });

  test("waiting and falling each spend an idle frame", () => {
    const idle = { forward: 0, strafe: 0, jump: false, yaw: 0, pitch: 0 };
    expect(buildFrame({ ...IDLE, wait: true }, NO_TURN, false)).toEqual(idle);
    expect(buildFrame(IDLE, NO_TURN, true)).toEqual(idle);
  });
});

test.each<[TickKind, Partial<Controls>, number, boolean]>([
  ["moving", { forward: 1 }, 100, true],
  ["moving", { strafe: -1 }, 0, false],
  ["turning", {}, 100, true],
  ["waiting", { wait: true }, 0, true],
  ["airborne", { jump: true }, 0, true],
  ["airborne", {}, 0, false],
])("a tick is %s with %o, yaw %i, grounded %s", (kind, keys, yaw, grounded) => {
  const turn = { yaw, pitch: 0 };
  const frame = buildFrame({ ...IDLE, ...keys }, turn, !grounded);
  expect(frame && tickKind(frame, grounded)).toBe(kind);
});

describe("buildTimeline", () => {
  test("joins runs and ends with the unspent time", () => {
    const kinds: TickKind[] = ["moving", "moving", "turning", "moving"];
    expect(buildTimeline(kinds, 10)).toEqual([
      { kind: "moving", ticks: 2 },
      { kind: "turning", ticks: 1 },
      { kind: "moving", ticks: 1 },
      { kind: "unspent", ticks: 6 },
    ]);
  });

  test("a full slice has no unspent segment", () => {
    expect(buildTimeline(["waiting", "waiting"], 2)).toEqual([
      { kind: "waiting", ticks: 2 },
    ]);
  });
});
