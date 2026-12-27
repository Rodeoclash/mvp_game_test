defmodule FpsGameWeb.RoomJSONTest do
  use ExUnit.Case, async: true

  alias FpsGameWeb.RoomJSON

  # Not valid UTF-8, so it cannot get into JSON as it is.
  @binary <<0, 255, 128>>

  test "started" do
    payload = %{
      slot: 1,
      players: [%{slot: 0, name: "Ann", bot: nil}, %{slot: 1, name: "Bot Camper", bot: :camper}],
      config_json: ~s({"tick_rate":60}),
      map: "office01",
      playback_speed: 0.5,
      planning_seconds: 10,
      match_seconds: 600
    }

    assert encode(:started, payload) == %{
             "slot" => 1,
             "players" => [
               %{"slot" => 0, "name" => "Ann", "bot" => nil},
               %{"slot" => 1, "name" => "Bot Camper", "bot" => "camper"}
             ],
             "config_b64" => Base.encode64(~s({"tick_rate":60})),
             "map" => "office01",
             "map_path" => "/maps/office01.json",
             "playback_speed" => 0.5,
             "planning_seconds" => 10,
             "match_seconds" => 600
           }
  end

  test "slice" do
    payload = %{
      index: 3,
      state: @binary,
      trace: @binary <> "trace",
      hash: "00ff00ff00ff00ff",
      scores: [%{slot: 0, frags: -1, health: 75, alive: true}],
      playback_ms: 2000,
      planning_ms: 10_000,
      match_ms_left: 5
    }

    encoded = %{
      "index" => 3,
      "state_b64" => Base.encode64(@binary),
      "trace_b64" => Base.encode64(@binary <> "trace"),
      "hash" => "00ff00ff00ff00ff",
      "scores" => [%{"slot" => 0, "frags" => -1, "health" => 75, "alive" => true}],
      "playback_ms" => 2000,
      "planning_ms" => 10_000,
      "match_ms_left" => 5
    }

    assert encode(:slice, payload) == encoded

    assert encode(:slice, %{payload | trace: nil, hash: nil}) ==
             %{encoded | "trace_b64" => nil, "hash" => nil}
  end

  test "lobby" do
    payload = %{
      phase: :lobby,
      map: "campus01",
      maps: ["office01", "campus01"],
      players: [
        %{name: "Ann", bot: nil, ready: true, connected: true, you: false},
        %{name: "Bot Camper", bot: :camper, ready: true, connected: true, you: false}
      ],
      min_players: 2,
      max_players: 6,
      last_result: nil
    }

    encoded = %{
      "phase" => "lobby",
      "map" => "campus01",
      "maps" => ["office01", "campus01"],
      "players" => [
        %{"name" => "Ann", "bot" => nil, "ready" => true, "connected" => true, "you" => false},
        %{"name" => "Bot Camper", "bot" => "camper", "ready" => true, "connected" => true, "you" => false}
      ],
      "min_players" => 2,
      "max_players" => 6,
      "last_result" => nil
    }

    assert encode(:lobby, payload) == encoded

    assert encode(:lobby, %{payload | last_result: result()}) ==
             %{encoded | "last_result" => encoded_result()}
  end

  test "status" do
    assert encode(:status, %{ready: [1], connected: [0, 1]}) == %{"ready" => [1], "connected" => [0, 1]}
  end

  test "finished" do
    assert encode(:finished, result()) == encoded_result()
  end

  defp result, do: %{scores: [%{slot: 0, name: "Ann", frags: 2}], winners: [0]}

  defp encoded_result do
    %{"scores" => [%{"slot" => 0, "name" => "Ann", "frags" => 2}], "winners" => [0]}
  end

  # The way the socket encodes it.
  defp encode(event, payload) do
    event |> RoomJSON.event(payload) |> Phoenix.json_library().encode!() |> JSON.decode!()
  end
end
