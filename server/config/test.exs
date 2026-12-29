import Config

config :fps_game, FpsGame.Rooms, demo_dir: Path.join(System.tmp_dir!(), "fps_game_test_demos")
config :fps_game, FpsGameWeb.DemoController, access: :open

# We don't run a server during test. If one is required,
# you can enable the server option below.
config :fps_game, FpsGameWeb.Endpoint,
  http: [ip: {127, 0, 0, 1}, port: 4002],
  secret_key_base: "A6Hot8mFcHVp5NhcKvvf+X4ms1UjUP7glpNd/tsc2aS0j7vq0cc+mGtNjByhjSOP",
  server: false

# Print only warnings and errors during test
config :logger, level: :warning

# Initialize plugs at runtime for faster test compilation
config :phoenix, :plug_init_mode, :runtime

# Sort query params output of verified routes for robust url comparisons
config :phoenix,
  sort_verified_routes_query_params: true

# Enable helpful, but potentially expensive runtime checks
config :phoenix_live_view,
  enable_expensive_runtime_checks: true
