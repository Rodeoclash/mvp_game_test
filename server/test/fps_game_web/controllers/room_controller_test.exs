defmodule FpsGameWeb.RoomControllerTest do
  use FpsGameWeb.ConnCase, async: true

  import FpsGame.TestRooms

  alias FpsGame.Rooms

  # The elements that the client looks up, see assets/js/src/room.
  @page_testids ~w(room-message room-name-form room-name room-join room-refused room-lobby room-game
                   room-result result-continue)
  @lobby_testids ~w(lobby-link lobby-copy lobby-players lobby-need lobby-ready lobby-leave
                    lobby-last-result lobby-map lobby-bot-style lobby-add-bot)
  @match_testids ~w(view players own-name countdown ready-state match-clock scoreboard
                    scoreboard-rows)

  # The elements that the constructor of Hud looks up, see assets/js/src/game/hud.ts.
  @hud_testids ~w(phase slice-index ticks-used ticks-per-slice seconds-used seconds-per-slice
                  seconds-armed ghost-position timeline-segments playhead zone zone-status
                  zone-radius zone-arming zone-reason zone-next zone-next-arming looking-around zone-notice hit-marker health frags
                  bullet-count events grenade grenade-status grenade-distance live-grenades
                  burst-left burst-banks health-bar help help-hint hud hud-info hud-status
                  hud-combat hud-health hud-budget hud-loadout)

  test "POST /r opens a room and goes to it", %{conn: conn} do
    "/r/" <> room_id = conn |> post(~p"/r") |> redirected_to()
    close_room_on_exit(room_id)

    assert Rooms.exists?(room_id)
    assert conn |> get(~p"/r/#{room_id}") |> html_response(200)
  end

  test "the home page has a button that opens a room", %{conn: conn} do
    html = conn |> get(~p"/") |> html_response(200) |> LazyHTML.from_document()
    assert_create_button(html)
  end

  describe "GET /r/:id" do
    test "has the elements the client looks up", %{conn: conn} do
      room_id = create_room()
      conn = get(conn, ~p"/r/#{room_id}")
      root = conn |> html_response(200) |> LazyHTML.from_document() |> LazyHTML.query("[data-room]")

      assert get_resp_header(conn, "x-robots-tag") == ["noindex"]
      assert LazyHTML.attribute(root, "data-room") == [room_id]
      assert LazyHTML.attribute(root, "data-bootstrap-url") == [~p"/api/room"]

      for id <- @page_testids do
        assert {id, count(root, "[data-testid=#{id}]")} == {id, 1}
      end

      for id <- @lobby_testids do
        assert {id, count(root, "[data-testid=room-lobby] [data-testid=#{id}]")} == {id, 1}
      end

      for section <- ~w(room-result lobby-last-result), id <- ~w(result-winners result-scores) do
        assert {id, count(root, "[data-testid=#{section}] [data-testid=#{id}]")} == {id, 1}
      end

      for id <- @match_testids ++ @hud_testids do
        assert {id, count(root, "[data-testid=room-game] [data-testid=#{id}]")} == {id, 1}
      end
    end

    test "offers a new room when there is none", %{conn: conn} do
      room_id = create_room()
      close_room(room_id)

      for id <- [room_id, "nonsense"] do
        html = conn |> get(~p"/r/#{id}") |> html_response(404) |> LazyHTML.from_document()
        assert count(html, "[data-room]") == 0
        assert_create_button(html)
      end
    end
  end

  test "GET /api/room has what the client needs to start", %{conn: conn} do
    body = conn |> get(~p"/api/room") |> json_response(200)

    assert body |> Map.keys() |> Enum.sort() == ~w(presentation wasm_path)
    assert conn |> get(body["wasm_path"]) |> response(200)

    assert body["presentation"] |> Map.keys() |> Enum.sort() ==
             ~w(aim_ease_seconds mark_mode mouse_sensitivity_cdeg_per_px playback_speed trail_mode zone_resize_step_m)
  end

  defp assert_create_button(html) do
    assert count(html, "form[action='/r'][method=post] input[name=_csrf_token]") == 1
    assert count(html, "form[action='/r'] [data-testid=create-room]") == 1
  end

  defp count(html, selector), do: html |> LazyHTML.query(selector) |> Enum.count()
end
