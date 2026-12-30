import { expect, test } from "vitest";
import { runs } from "../../src/game/trails";
import {
  lower,
  raise,
  watchesFrom,
  watchThatIsUp,
  withoutTick,
} from "../../src/game/watches";
import type { Watch, Zone } from "../../src/wire";

const TICKS = 90;

const zone = (x: number): Zone => ({ anchor: { x, y: 0, z: 0 }, radius: 1 });

function watch(start: number, end: number, x = 0, isKept = false): Watch {
  return { zone: zone(x), start, end, isKept };
}

test("a zone is up from where it is raised to where it is lowered", () => {
  const up = raise([], zone(0), 10, TICKS);
  expect(up).toEqual([watch(10, TICKS)]);
  expect(watchThatIsUp(up ?? [], TICKS)).toEqual(watch(10, TICKS));
  const down = lower(up ?? [], 30);
  expect(down).toEqual([watch(10, 30)]);
  expect(watchThatIsUp(down, TICKS)).toBeNull();
  // What is down already stays as it was.
  expect(lower(down, 50)).toEqual(down);
});

test("raising with one up lowers it there, and starts a new one", () => {
  const first = raise([], zone(0), 10, TICKS) ?? [];
  expect(raise(first, zone(1), 25, TICKS)).toEqual([
    watch(10, 25),
    watch(25, TICKS, 1),
  ]);
});

test("raising again before any time has passed moves the zone", () => {
  const kept = [watch(0, TICKS, 0, true)];
  expect(raise(kept, zone(1), 0, TICKS)).toEqual([watch(0, TICKS, 1)]);
  const three = [watch(0, 5), watch(8, 20), watch(20, TICKS)];
  expect(raise(three, zone(1), 20, TICKS)).toEqual([
    watch(0, 5),
    watch(8, 20),
    watch(20, TICKS, 1),
  ]);
  expect(lower(three, 20)).toEqual([watch(0, 5), watch(8, 20)]);
});

test("a trail tells the times apart in which a zone was up", () => {
  const flags = [true, false, false, true, true, false, true];
  expect(runs(flags)).toEqual([
    [0, 1],
    [3, 5],
    [6, 7],
  ]);
  expect(runs([])).toEqual([]);
});

test("a plan has room for three", () => {
  const three = [watch(0, 5), watch(8, 20), watch(20, TICKS)];
  expect(raise(three, zone(1), 21, TICKS)).toBeNull();
  expect(raise(lower(three, 30), zone(1), 40, TICKS)).toBeNull();
});

test("the rest of a plan goes on with what is up", () => {
  const watches = [watch(0, 5), watch(8, 20), watch(30, TICKS)];
  expect(watchesFrom(watches, 0)).toEqual(watches);
  expect(watchesFrom(watches, 8)).toEqual([watch(0, 12), watch(22, 82)]);
  expect(watchesFrom(watches, 9)).toEqual([
    watch(0, 11, 0, true),
    watch(21, 81),
  ]);
  expect(watchesFrom(watches, 40)).toEqual([watch(0, 50, 0, true)]);
  expect(watchesFrom([watch(0, 5)], 5)).toEqual([]);
});

test("a tick that is taken out moves what comes after it", () => {
  const watches = [watch(0, 5), watch(8, 20), watch(30, TICKS)];
  expect(withoutTick(watches, 25, TICKS)).toEqual([
    watch(0, 5),
    watch(8, 20),
    watch(29, TICKS),
  ]);
  expect(withoutTick(watches, 8, TICKS)).toEqual([
    watch(0, 5),
    watch(8, 19),
    watch(29, TICKS),
  ]);
  // One that lasted for that tick only is gone.
  expect(withoutTick([watch(8, 9)], 8, TICKS)).toEqual([]);
});
