// None is like the yellow of the tracers.
const TINTS = [
  "#e8e8e8",
  "#2f7bff",
  "#c93cff",
  "#ff5a36",
  "#12bfae",
  "#ff6fb5",
  "#8a5a2b",
];

/** The colour that tells the player at index `player` apart. */
export function tintOf(player: number): string {
  return TINTS[player % TINTS.length];
}
