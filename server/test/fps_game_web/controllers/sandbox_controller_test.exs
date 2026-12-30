defmodule FpsGameWeb.SandboxControllerTest do
  use FpsGameWeb.ConnCase, async: true

  test "GET /sandbox has the elements the client looks up", %{conn: conn} do
    html = conn |> get(~p"/sandbox") |> html_response(200) |> LazyHTML.from_document()

    assert html |> LazyHTML.query("[data-sandbox] canvas") |> Enum.count() == 1
    assert html |> LazyHTML.query("[data-sandbox] [data-testid=tuning-panel][hidden]") |> Enum.count() == 1
  end

  describe "GET /api/sandbox" do
    test "returns the configured constants", %{conn: conn} do
      conn = get(conn, ~p"/api/sandbox")
      body = json_response(conn, 200)

      assert get_resp_header(conn, "x-robots-tag") == ["noindex"]
      assert body["tuning"]["sim"] == JSON.decode!(FpsGame.Sim.config_json())

      assert body["tuning"]["presentation"] |> Map.keys() |> Enum.sort() ==
               ~w(aim_ease_seconds mark_mode mouse_sensitivity_cdeg_per_px playback_speed trail_mode zone_resize_step_m)

      assert body["tuning"]["presentation"]["playback_speed"] ==
               Application.fetch_env!(:fps_game, FpsGame.Rooms)[:playback_speed]

      assert [_ | _] = body["tuning"]["dummies"]
    end

    test "points at files this server serves", %{conn: conn} do
      body = conn |> get(~p"/api/sandbox") |> json_response(200)

      assert conn |> get(body["wasm_path"]) |> response(200)
      assert %{"name" => "arena01"} = conn |> get(body["map_path"]) |> response(200) |> JSON.decode!()
    end
  end
end
