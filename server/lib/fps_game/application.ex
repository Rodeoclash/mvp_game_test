defmodule FpsGame.Application do
  # See https://elixir.hexdocs.pm/Application.html
  # for more information on OTP Applications
  @moduledoc false

  use Application

  @impl true
  def start(_type, _args) do
    children = [
      FpsGameWeb.Telemetry,
      {DNSCluster, query: Application.get_env(:fps_game, :dns_cluster_query) || :ignore},
      {Phoenix.PubSub, name: FpsGame.PubSub},
      {FpsGame.Sim.Compiled, FpsGame.Sim.wasm_path()},
      FpsGame.Rooms.Supervisor,
      # Start a worker by calling: FpsGame.Worker.start_link(arg)
      # {FpsGame.Worker, arg},
      # Start to serve requests, typically the last entry
      FpsGameWeb.Endpoint
    ]

    # See https://elixir.hexdocs.pm/Supervisor.html
    # for other strategies and supported options
    opts = [strategy: :one_for_one, name: FpsGame.Supervisor]
    Supervisor.start_link(children, opts)
  end

  # Tell Phoenix to update the endpoint configuration
  # whenever the application is updated.
  @impl true
  def config_change(changed, _new, removed) do
    FpsGameWeb.Endpoint.config_change(changed, removed)
    :ok
  end
end
