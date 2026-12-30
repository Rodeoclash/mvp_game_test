import { MAX_WATCHES, type Watch, type Zone } from "../wire";

/** The watch that lasts up to the end of a slice of `ticks` ticks, if one does. */
export function watchThatIsUp(
  watches: readonly Watch[],
  ticks: number,
): Watch | null {
  const last = watches.at(-1);
  return last?.end === ticks ? last : null;
}

/**
 * Raises `zone` at `tick`, up to the end of a slice of `ticks` ticks, and lowers the
 * one that is up. `null` if that would be one too many.
 */
export function raise(
  watches: readonly Watch[],
  zone: Zone,
  tick: number,
  ticks: number,
): Watch[] | null {
  const before = lower(watches, tick);
  if (before.length === MAX_WATCHES) return null;
  return [...before, { zone, start: tick, end: ticks, isKept: false }];
}

/** Ends every watch at `tick`. One that has not begun by then is gone. */
export function lower(watches: readonly Watch[], tick: number): Watch[] {
  return watches
    .filter(({ start }) => start < tick)
    .map((watch) => (watch.end > tick ? { ...watch, end: tick } : watch));
}

/**
 * What is left of the watches once the first `tick` ticks are over, counted from
 * there. One that is going on then is kept.
 */
export function watchesFrom(watches: readonly Watch[], tick: number): Watch[] {
  return watches
    .filter(({ end }) => end > tick)
    .map(({ zone, start, end, isKept }) => ({
      zone,
      start: Math.max(0, start - tick),
      end: end - tick,
      isKept: isKept || start < tick,
    }));
}

/**
 * The watches of a plan whose frame at `tick` is taken out. One that is up to the end
 * of the slice, which has `ticks` ticks, stays that.
 */
export function withoutTick(
  watches: readonly Watch[],
  tick: number,
  ticks: number,
): Watch[] {
  return watches
    .map((watch) => ({
      ...watch,
      start: watch.start > tick ? watch.start - 1 : watch.start,
      end: watch.end > tick && watch.end < ticks ? watch.end - 1 : watch.end,
    }))
    .filter(({ start, end }) => start < end);
}
