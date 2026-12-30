import type { Session, SessionOptions } from "./session";
import type { ViewOptions } from "./view";

/** The simulation's constants. The keys are those of the server's config. */
export type Constants = Record<string, number>;

/** Whose trails show when a match begins. */
export const TRAIL_MODES = ["all", "off"] as const;

/** Whether the places that matter to the sides are marked. */
export const MARK_MODES = ["all", "off"] as const;

/** The constants of the client alone, also from the server's config. */
export type Presentation = {
  playback_speed: number;
  mouse_sensitivity_cdeg_per_px: number;
  zone_resize_step_m: number;
  /** Wall-clock time. */
  aim_ease_seconds: number;
  trail_mode: (typeof TRAIL_MODES)[number];
  mark_mode: (typeof MARK_MODES)[number];
};

/** The options of a session for the player at index `player`. */
export function sessionOptions(
  constants: Constants,
  presentation: Presentation,
  player: number,
): SessionOptions {
  return {
    player,
    tickRate: constants.tick_rate,
    playbackSpeed: presentation.playback_speed,
    zone: {
      minRadius: constants.zone_min_radius,
      maxRadius: constants.zone_max_radius,
      resizeStep: presentation.zone_resize_step_m,
    },
    aimEaseSeconds: presentation.aim_ease_seconds,
    showsTrails: presentation.trail_mode === "all",
  };
}

/** The options to draw `session` with. `names` are those of all players. */
export function viewOptions(
  constants: Constants,
  presentation: Presentation,
  session: Session,
  names: readonly string[],
): ViewOptions {
  return {
    arenaScale: constants.arena_scale,
    eyeHeight: constants.eye_height,
    fov: constants.fov_deg,
    playerRadius: constants.player_radius,
    playerHeight: constants.player_height,
    playerHealth: constants.player_health,
    grenadeRadius: constants.grenade_radius,
    bulletSpeed: constants.bullet_speed,
    tickRate: constants.tick_rate,
    ticksPerSlice: session.ticksPerSlice,
    showsMarks: presentation.mark_mode === "all",
    player: session.player,
    names,
  };
}
