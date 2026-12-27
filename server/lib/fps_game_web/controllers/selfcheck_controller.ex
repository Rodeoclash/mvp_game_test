defmodule FpsGameWeb.SelfcheckController do
  use FpsGameWeb, :controller

  alias FpsGame.Selfcheck

  @spec index(Plug.Conn.t(), map()) :: Plug.Conn.t()
  def index(conn, _params) do
    render(conn, :index, page_title: "Simulation self-check")
  end

  @spec show(Plug.Conn.t(), map()) :: Plug.Conn.t()
  def show(conn, _params) do
    result = Selfcheck.run()

    json(conn, %{
      abi_version: result.abi_version,
      config_b64: Base.encode64(result.config_json),
      wasm_path: ~p"/sim/sim.wasm",
      map_path: ~p"/maps/arena01.json",
      map_paths: Map.new(result.scenarios, &{&1.map, ~p"/maps/#{&1.map <> ".json"}"}),
      scenarios: Enum.map(result.scenarios, &scenario_json/1)
    })
  end

  defp scenario_json(scenario) do
    %{scenario | slices: Enum.map(scenario.slices, &Map.take(&1, [:plans, :hash]))}
  end
end
