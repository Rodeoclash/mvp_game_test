defmodule FpsGameWeb.SandboxController do
  use FpsGameWeb, :controller

  alias FpsGame.Sim

  @spec index(Plug.Conn.t(), map()) :: Plug.Conn.t()
  def index(conn, _params) do
    render(conn, :index, page_title: "Sandbox")
  end

  @spec show(Plug.Conn.t(), map()) :: Plug.Conn.t()
  def show(conn, _params) do
    presentation =
      :fps_game
      |> Application.fetch_env!(__MODULE__)
      |> Keyword.fetch!(:presentation)

    json(conn, %{
      wasm_path: ~p"/sim/sim.wasm",
      map_path: ~p"/maps/arena01.json",
      tuning: %{
        sim: JSON.decode!(Sim.config_json()),
        presentation: Map.new(presentation)
      }
    })
  end
end
