defmodule FpsGameWeb.SelfcheckControllerTest do
  use FpsGameWeb.ConnCase, async: true

  test "GET /selfcheck has the element the client renders into", %{conn: conn} do
    html = conn |> get(~p"/selfcheck") |> html_response(200) |> LazyHTML.from_document()
    assert html |> LazyHTML.query("[data-selfcheck]") |> Enum.count() == 1
  end

  describe "GET /api/selfcheck" do
    test "returns the golden scenarios with the hashes this server computed", %{conn: conn} do
      conn = get(conn, ~p"/api/selfcheck")
      body = json_response(conn, 200)

      assert get_resp_header(conn, "x-robots-tag") == ["noindex"]

      assert body |> Map.keys() |> Enum.sort() ==
               ~w(abi_version config_b64 map_path scenarios wasm_path)

      assert body["abi_version"] == 4
      assert Base.decode64!(body["config_b64"]) == read_priv!("sim_fixtures/config.json")
      assert %{"scenarios" => body["scenarios"]} == JSON.decode!(read_priv!("sim_fixtures/golden.json"))
    end

    test "points at files this server serves", %{conn: conn} do
      body = conn |> get(~p"/api/selfcheck") |> json_response(200)

      assert conn |> get(body["wasm_path"]) |> response(200) == File.read!(FpsGame.Sim.wasm_path())
      assert conn |> get(body["map_path"]) |> response(200) == read_priv!("static/maps/arena01.json")
    end
  end

  defp read_priv!(path) do
    :fps_game |> Application.app_dir(Path.join("priv", path)) |> File.read!()
  end
end
