defmodule FpsGameWeb.SandboxController do
  use FpsGameWeb, :controller

  alias FpsGame.Sim

  @spec index(Plug.Conn.t(), map()) :: Plug.Conn.t()
  def index(conn, _params) do
    render(conn, :index, page_title: "Sandbox")
  end

  @spec show(Plug.Conn.t(), map()) :: Plug.Conn.t()
  def show(conn, _params) do
    config = Application.fetch_env!(:fps_game, __MODULE__)
    playback_speed = :fps_game |> Application.fetch_env!(FpsGame.Rooms) |> Keyword.fetch!(:playback_speed)

    json(conn, %{
      wasm_path: ~p"/sim/sim.wasm",
      map_path: ~p"/maps/arena01.json",
      tuning: %{
        sim: JSON.decode!(Sim.config_json()),
        presentation: config |> Keyword.fetch!(:presentation) |> Map.new() |> Map.put(:playback_speed, playback_speed),
        dummies: Keyword.fetch!(config, :dummies)
      }
    })
  end
end
