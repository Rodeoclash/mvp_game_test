defmodule FpsGame.SelfcheckTest do
  use ExUnit.Case, async: true

  alias FpsGame.Selfcheck

  test "every slice reproduces its golden hash" do
    result = Selfcheck.run()

    assert result.abi_version == 4
    assert %{"tick_rate" => 60} = JSON.decode!(result.config_json)

    assert Enum.map(result.scenarios, &{&1.name, &1.player_count, length(&1.slices)}) == [
             {"solo_walk_turn_jump", 1, 4},
             {"ramp_and_step", 3, 3},
             {"six_players_mixed", 6, 5},
             {"combat", 4, 4},
             {"blocking", 4, 3}
           ]

    for scenario <- result.scenarios, {slice, index} <- Enum.with_index(scenario.slices) do
      assert length(slice.plans) == scenario.player_count
      assert {scenario.name, index, slice.hash} == {scenario.name, index, slice.golden_hash}
    end
  end

  test "leaves no simulation running" do
    links = Process.info(self(), :links)
    Selfcheck.run()
    assert Process.info(self(), :links) == links
  end
end
