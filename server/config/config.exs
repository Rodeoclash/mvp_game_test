# This file is responsible for configuring your application
# and its dependencies with the aid of the Config module.
#
# This configuration file is loaded before any dependency and
# is restricted to this project.

# General application configuration
import Config

# Configure esbuild (the version is required)
config :esbuild,
  version: "0.25.4",
  fps_game: [
    args:
      ~w(js/src/app.ts --bundle --target=es2022 --outdir=../priv/static/assets/js --external:/fonts/* --external:/images/* --alias:@=.),
    cd: Path.expand("../assets", __DIR__),
    env: %{"NODE_PATH" => [Path.expand("../deps", __DIR__), Mix.Project.build_path()]}
  ]

# Rooms, see SPEC.md section 8. None of these reach the simulation core. Seconds are
# wall-clock time.
config :fps_game, FpsGame.Rooms,
  # Upper bound on the planning phase
  planning_seconds: 20,
  match_seconds: 600,
  # The map has a spawn point for each player
  max_players: 6,
  min_players: 2,
  # Speed of action-phase playback, 1.0 being real time
  playback_speed: 0.5,
  # How long a room stays open with nobody connected
  empty_room_ttl_seconds: 300,
  # The maps that the players of a room choose from, files in priv/static/maps
  maps: ["office02", "office01", "campus01"],
  # The one that a new room starts with
  map: "office02",
  # Where the demos of matches are written. DEMO_DIR in the environment overrides it.
  demo_dir: Path.expand("../../demos", __DIR__)

# Game constants, see SPEC.md section 8. Passed to the simulation core at match start.
# Tests of the core have values of their own in priv/sim_fixtures/config.json, which needs
# the same keys.
config :fps_game, FpsGame.Sim,
  constants: [
    action_seconds: 1.5,
    tick_rate: 60,
    turn_rate_deg_per_s: 720.0,
    move_speed: 10.5,
    # Walking speed and turn rate are multiplied by this while a player spends the time
    # that it left unused in the slice before
    burst_factor: 1.5,
    jump_velocity: 6.0,
    gravity: 20.0,
    arena_scale: 1.0,
    player_radius: 0.4,
    player_height: 1.8,
    step_height: 0.3,
    max_slope_deg: 45.0,
    # Metres from the feet to the eye, which is also the camera
    eye_height: 1.6,
    # Horizontal field of view
    fov_deg: 90.0,
    zone_min_radius: 0.5,
    zone_max_radius: 4.0,
    # Walking speed is multiplied by this while a player has a zone up
    watch_move_factor: 0.5,
    # Ticks in a row that a zone is on the same target before it fires at it, with the
    # smallest zone right in front of a player who stands, no time given to it, and the
    # target in the centre of the view. The next four add to it, and the one after them
    # takes off.
    aim_base_ticks: 14,
    # Added for the largest zone
    aim_zone_radius_ticks: 12,
    # Added for a target at the edge of the view
    aim_off_centre_ticks: 4,
    # Added for every 10 m from the eye to the anchor
    aim_distance_ticks: 3,
    # Added for a player who moves at move_speed, half of it when the zone slows the walk
    aim_self_speed_ticks: 6,
    # Taken off for a zone that has the whole slice, and in proportion for less. Aiming
    # never takes less than 1 tick.
    aim_commit_ticks: 12,
    fire_interval_ticks: 6,
    bullet_speed: 400.0,
    bullet_damage: 40,
    player_health: 100,
    # Speed of every throw, in metres per second
    grenade_speed: 25.0,
    # A view above the horizon throws at this many times its pitch, so that the longest
    # throw does not need a look at the sky
    grenade_pitch_scale: 2.0,
    # Radius of the ball that a grenade is, in metres
    grenade_body_radius: 0.05,
    # Share of its speed into a surface with which a grenade bounces off it
    grenade_restitution: 0.2,
    # Friction between a grenade and the level
    grenade_friction: 2.0,
    # How fast a grenade loses its spin, per second, which stops it from rolling on
    # forever
    grenade_roll_damping: 20.0,
    # A blast does nothing beyond this many metres
    grenade_radius: 6.0,
    # Damage at the grenade itself, falling evenly to none at the radius
    grenade_damage: 100,
    # From the tick of the throw to the blast, one and a half slices
    grenade_fuse_ticks: 135,
    # Whole slices after the one of the throw in which its owner has no grenade
    grenade_cooldown_slices: 2,
    # Metres that a player has to get away from where a slice began for the others to see
    # where it went
    trail_min_distance: 0.5
  ]

# Who can see the recorded matches: :open, {:password, password} or :closed
config :fps_game, FpsGameWeb.DemoController, access: :closed

# Configure the endpoint
config :fps_game, FpsGameWeb.Endpoint,
  url: [host: "localhost"],
  adapter: Bandit.PhoenixAdapter,
  render_errors: [
    formats: [html: FpsGameWeb.ErrorHTML, json: FpsGameWeb.ErrorJSON],
    layout: false
  ],
  pubsub_server: FpsGame.PubSub,
  live_view: [signing_salt: "HHF99TZZ"]

# How the client shows the game. None of these reach the simulation core.
config :fps_game, FpsGameWeb.Presentation,
  # Hundredths of a degree turned per pixel of mouse movement
  mouse_sensitivity_cdeg_per_px: 10.0,
  # Metres that one step of the mouse wheel adds to the radius of a zone
  zone_resize_step_m: 0.5,
  # Seconds of wall-clock time in which the camera turns onto what its player aims at
  aim_ease_seconds: 0.12,
  # Whether a match begins with the paths of the others in the last slice on show: "all" or "off".
  # A key toggles them.
  trail_mode: "all",
  # Whether the objective and the extraction areas of a map that has them are marked: "all" or "off"
  mark_mode: "all"

config :fps_game, FpsGameWeb.SandboxController,
  # The players to shoot at, in spawn order after the user's. The kinds are in
  # assets/js/src/sandbox/dummies.ts.
  dummies: ~w(square still strafe jump)

config :fps_game,
  generators: [timestamp_type: :utc_datetime]

# Configure Elixir's Logger
config :logger, :default_formatter,
  format: "$time $metadata[$level] $message\n",
  metadata: [:request_id]

# Keep the tokens of players out of the logs
config :phoenix, :filter_parameters, ["password", "token"]

# Use Jason for JSON parsing in Phoenix
config :phoenix, :json_library, Jason

# Configure LiveView
config :phoenix_live_view,
  # the attribute set on all root tags. Used for Phoenix.LiveView.ColocatedCSS.
  root_tag_attribute: "phx-r"

# Import environment specific config. This must remain at the bottom
# of this file so it overrides the configuration defined above.
import_config "#{config_env()}.exs"
