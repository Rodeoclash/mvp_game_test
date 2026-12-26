defmodule FpsGameWeb.SandboxController do
  use FpsGameWeb, :controller

  alias FpsGame.Sim
  alias FpsGameWeb.Presentation

  @spec index(Plug.Conn.t(), map()) :: Plug.Conn.t()
  def index(conn, _params) do
    render(conn, :index, page_title: "Sandbox")
  end

  @spec show(Plug.Conn.t(), map()) :: Plug.Conn.t()
  def show(conn, _params) do
    config = Application.fetch_env!(:fps_game, __MODULE__)

    json(conn, %{
      wasm_path: ~p"/sim/sim.wasm",
      map_path: ~p"/maps/arena01.json",
      tuning: %{
        sim: JSON.decode!(Sim.config_json()),
        presentation: Presentation.constants(),
        dummies: Keyword.fetch!(config, :dummies)
      }
    })
  end
end
