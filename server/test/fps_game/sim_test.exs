defmodule FpsGame.SimTest do
  use ExUnit.Case, async: true
  use ExUnitProperties

  alias FpsGame.Sim

  # Centidegrees per tick allowed by the configured turn rate.
  @turn_cap 600
  @ticks_per_slice 60
  @max_i16 32_767

  describe "the compiled module" do
    test "imports nothing and exports the ABI" do
      {:ok, store} = Wasmex.Store.new()
      {:ok, module} = Wasmex.Module.compile(store, File.read!(Sim.wasm_path()))
      exports = Wasmex.Module.exports(module)

      assert Wasmex.Module.imports(module) == %{}
      assert %{"memory" => {:memory, _}} = exports

      assert Map.filter(exports, fn {_name, export} -> elem(export, 0) == :fn end) == %{
               "sim_abi_version" => {:fn, [], [:i32]},
               "sim_alloc" => {:fn, [:i32], [:i32]},
               "sim_free" => {:fn, [:i32, :i32], []},
               "sim_init" => {:fn, [:i32, :i32, :i32, :i32], [:i32]},
               "sim_ticks_per_slice" => {:fn, [], [:i32]},
               "sim_turn_cap" => {:fn, [], [:i32]},
               "sim_initial_state" => {:fn, [:i32], [:i32]},
               "sim_validate_plan" => {:fn, [:i32, :i32], [:i32]},
               "sim_resolve" => {:fn, [:i32, :i32, :i32, :i32], [:i32]},
               "sim_preview" => {:fn, [:i32, :i32, :i32, :i32, :i32], [:i32]},
               "sim_out_ptr" => {:fn, [], [:i32]},
               "sim_out_len" => {:fn, [], [:i32]}
             }
    end
  end

  describe "open/2" do
    test "accepts the configured constants" do
      assert {:ok, sim} = Sim.open(Sim.config_json(), arena())
      assert Sim.abi_version(sim) == 2
      assert Sim.ticks_per_slice(sim) == @ticks_per_slice
      assert Sim.turn_cap(sim) == @turn_cap
    end

    test "rejects a bad config" do
      unknown_key = Sim.config_json() |> JSON.decode!() |> Map.put("unknown", 1) |> JSON.encode!()

      assert Sim.open("not json", arena()) == {:error, :bad_config}
      assert Sim.open("", arena()) == {:error, :bad_config}
      assert Sim.open(unknown_key, arena()) == {:error, :bad_config}
    end

    test "rejects a map without spawns" do
      map = arena() |> JSON.decode!() |> Map.put("spawns", []) |> JSON.encode!()
      assert Sim.open(Sim.config_json(), map) == {:error, :bad_map}
    end

    test "leaves nothing running after a failure" do
      links = Process.info(self(), :links)
      assert {:error, :bad_config} = Sim.open("{}", arena())
      assert Process.info(self(), :links) == links
    end
  end

  describe "initial_state/2" do
    setup :open_sim

    test "encodes every player", %{sim: sim} do
      assert {:ok, state} = Sim.initial_state(sim, 6)
      assert byte_size(state) == 7 + 25 * 6
      assert <<1::little-16, 6, 0::little-32, _players::binary>> = state
    end

    test "needs between one player and one per spawn", %{sim: sim} do
      assert Sim.initial_state(sim, 0) == {:error, :bad_player_count}
      assert Sim.initial_state(sim, 9) == {:error, :bad_player_count}
    end
  end

  describe "validate_plan/2" do
    setup :open_sim

    test "accepts a valid plan", %{sim: sim} do
      assert Sim.validate_plan(sim, plan([])) == :ok
      assert Sim.validate_plan(sim, plan([frame(forward: 1, strafe: -1, jump: 1)])) == :ok
      assert Sim.validate_plan(sim, plan([frame(yaw: -360, pitch: 480)])) == :ok
    end

    test "rejects a length that disagrees with the frame count", %{sim: sim} do
      assert Sim.validate_plan(sim, <<>>) == {:error, :bad_plan_encoding}
      assert Sim.validate_plan(sim, <<1::little-16>>) == {:error, :bad_plan_encoding}
      assert Sim.validate_plan(sim, plan([]) <> <<0>>) == {:error, :bad_plan_encoding}
    end

    test "rejects a plan longer than a slice", %{sim: sim} do
      plan = plan(List.duplicate(frame([]), @ticks_per_slice + 1))
      assert Sim.validate_plan(sim, plan) == {:error, :plan_too_long}
    end

    test "rejects a move outside the unit range", %{sim: sim} do
      assert Sim.validate_plan(sim, plan([frame(forward: 2)])) == {:error, :plan_bad_move}
      assert Sim.validate_plan(sim, plan([frame(strafe: -2)])) == {:error, :plan_bad_move}
    end

    test "rejects unknown flags", %{sim: sim} do
      assert Sim.validate_plan(sim, plan([frame(jump: 2)])) == {:error, :plan_bad_flags}
    end

    test "rejects a turn over the cap", %{sim: sim} do
      plan = plan([frame(yaw: @turn_cap, pitch: 1)])
      assert Sim.validate_plan(sim, plan) == {:error, :plan_turn_rate}
    end

    property "rejects any frame over the turn cap", %{sim: sim} do
      check all before <- list_of(valid_frame(), max_length: 10),
                fast <- frame_over_turn_cap(),
                rest <- list_of(valid_frame(), max_length: 10) do
        assert Sim.validate_plan(sim, plan(before ++ [fast | rest])) == {:error, :plan_turn_rate}
      end
    end

    property "rejects any plan longer than a slice", %{sim: sim} do
      check all frames <-
                  list_of(valid_frame(),
                    min_length: @ticks_per_slice + 1,
                    max_length: 2 * @ticks_per_slice
                  ) do
        assert Sim.validate_plan(sim, plan(frames)) == {:error, :plan_too_long}
      end
    end
  end

  describe "resolve/3" do
    setup :open_sim

    test "returns the next state, the trace and the state hash", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 2)

      assert {:ok, resolved} = Sim.resolve(sim, state, [plan([frame(forward: 1)]), plan([])])
      assert <<1::little-16, 2, 1::little-32, _players::binary-size(50)>> = resolved.state

      assert <<2, @ticks_per_slice::little-16, records::binary>> = resolved.trace
      assert byte_size(records) == 21 * 2 * @ticks_per_slice

      assert resolved.hash == fnv1a_hex(resolved.state)
    end

    test "agrees with the native build on every golden slice" do
      %{"scenarios" => scenarios} = JSON.decode!(read_priv!("sim_fixtures/golden.json"))
      {:ok, sim} = Sim.open(read_priv!("sim_fixtures/config.json"), arena())
      assert scenarios != []

      for scenario <- scenarios do
        {:ok, state} = Sim.initial_state(sim, scenario["player_count"])

        scenario["slices"]
        |> Enum.with_index()
        |> Enum.reduce(state, fn {slice, index}, state ->
          plans = Enum.map(slice["plans"], &Base.decode16!(&1, case: :lower))
          assert {:ok, resolved} = Sim.resolve(sim, state, plans)

          assert {scenario["name"], index, resolved.hash} ==
                   {scenario["name"], index, slice["hash"]}

          resolved.state
        end)
      end
    end

    test "gives the same bytes on separate instances", %{sim: sim} do
      {:ok, other} = Sim.open(Sim.config_json(), arena())
      {:ok, state} = Sim.initial_state(sim, 2)

      plans = [
        plan(List.duplicate(frame(forward: 1, yaw: 123, pitch: -45), @ticks_per_slice)),
        plan([frame(strafe: 1, jump: 1)])
      ]

      # Work done earlier on one instance must not influence its later results.
      assert {:ok, _resolved} = Sim.resolve(other, state, Enum.reverse(plans))

      assert Sim.initial_state(other, 2) == {:ok, state}
      assert {:ok, resolved} = Sim.resolve(sim, state, plans)
      assert Sim.resolve(other, state, plans) == {:ok, resolved}
    end

    test "needs exactly one plan per player", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 2)

      for count <- [0, 1, 3] do
        assert Sim.resolve(sim, state, List.duplicate(plan([]), count)) ==
                 {:error, :bad_plan_encoding}
      end
    end

    test "rejects an invalid plan", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 2)

      assert Sim.resolve(sim, state, [plan([]), plan([frame(jump: 2)])]) ==
               {:error, :plan_bad_flags}
    end

    test "rejects a corrupt state", %{sim: sim} do
      assert Sim.resolve(sim, <<>>, [plan([])]) == {:error, :bad_state}
    end

    property "resolves any valid plans", %{sim: sim} do
      check all player_count <- integer(1..6),
                plans <- list_of(valid_plan(), length: player_count),
                max_runs: 50 do
        {:ok, state} = Sim.initial_state(sim, player_count)

        assert Enum.all?(plans, &(Sim.validate_plan(sim, &1) == :ok))
        assert {:ok, resolved} = Sim.resolve(sim, state, plans)
        assert byte_size(resolved.state) == byte_size(state)
      end
    end
  end

  describe "preview/4" do
    setup :open_sim

    test "equals resolving the solo golden scenario" do
      %{"scenarios" => scenarios} = JSON.decode!(read_priv!("sim_fixtures/golden.json"))
      %{"slices" => slices} = Enum.find(scenarios, &(&1["name"] == "solo_walk_turn_jump"))
      {:ok, sim} = Sim.open(read_priv!("sim_fixtures/config.json"), arena())
      {:ok, state} = Sim.initial_state(sim, 1)

      Enum.reduce(slices, state, fn %{"plans" => [plan]}, state ->
        plan = Base.decode16!(plan, case: :lower)
        assert {:ok, resolved} = Sim.resolve(sim, state, [plan])
        assert {:ok, preview} = Sim.preview(sim, state, 0, pad_to_slice(plan))

        # The headers differ: only resolving moves on to the next slice.
        assert binary_part(preview.state, 0, 7) == binary_part(state, 0, 7)
        assert binary_part(preview.state, 7, 25) == binary_part(resolved.state, 7, 25)
        assert preview.trace == resolved.trace
        resolved.state
      end)
    end

    test "moves only the given player", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 3)
      <<before::binary-size(32), player::binary-size(25), rest::binary>> = state

      assert {:ok, preview} = Sim.preview(sim, state, 1, plan([frame(forward: 1)]))

      assert <<^before::binary-size(32), moved::binary-size(25), ^rest::binary>> = preview.state
      assert moved != player
      assert <<1, 1::little-16, _record::binary-size(21)>> = preview.trace
    end

    test "rejects bad input", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 2)

      assert Sim.preview(sim, state, 2, plan([])) == {:error, :bad_player_index}
      assert Sim.preview(sim, <<>>, 0, plan([])) == {:error, :bad_state}
      assert Sim.preview(sim, state, 0, plan([frame(jump: 2)])) == {:error, :plan_bad_flags}
    end
  end

  defp open_sim(_context) do
    {:ok, sim} = Sim.open(Sim.config_json(), arena())
    %{sim: sim}
  end

  defp arena, do: read_priv!("static/maps/arena01.json")

  defp read_priv!(path) do
    :fps_game |> Application.app_dir(Path.join("priv", path)) |> File.read!()
  end

  defp plan(frames), do: plan(frames, length(frames))
  defp plan(frames, count), do: IO.iodata_to_binary([<<count::little-16>> | frames])

  # Adds the idle frames that resolving plays after a short plan.
  defp pad_to_slice(plan) do
    <<count::little-16, frames::binary>> = plan
    plan([frames | List.duplicate(frame([]), @ticks_per_slice - count)], @ticks_per_slice)
  end

  defp frame(fields) do
    [forward, strafe, flags, yaw, pitch] =
      Enum.map([:forward, :strafe, :jump, :yaw, :pitch], &Keyword.get(fields, &1, 0))

    <<forward::signed-8, strafe::signed-8, flags, yaw::little-signed-16, pitch::little-signed-16>>
  end

  defp valid_plan do
    gen all frames <- list_of(valid_frame(), max_length: @ticks_per_slice) do
      plan(frames)
    end
  end

  defp valid_frame do
    gen all forward <- integer(-1..1),
            strafe <- integer(-1..1),
            jump <- integer(0..1),
            yaw <- integer(-@turn_cap..@turn_cap),
            max_pitch = max_pitch(yaw),
            pitch <- integer(-max_pitch..max_pitch) do
      frame(forward: forward, strafe: strafe, jump: jump, yaw: yaw, pitch: pitch)
    end
  end

  defp frame_over_turn_cap do
    gen all yaw <- integer(-@turn_cap..@turn_cap),
            pitch <- integer((max_pitch(yaw) + 1)..@max_i16),
            sign <- member_of([-1, 1]),
            swap <- boolean() do
      if swap,
        do: frame(yaw: sign * pitch, pitch: yaw),
        else: frame(yaw: yaw, pitch: sign * pitch)
    end
  end

  # The largest pitch delta allowed alongside `yaw`.
  defp max_pitch(yaw), do: floor(:math.sqrt(@turn_cap ** 2 - yaw ** 2))

  defp fnv1a_hex(bytes) do
    hash =
      for <<byte <- bytes>>, reduce: 0xCBF29CE484222325 do
        hash -> rem(Bitwise.bxor(hash, byte) * 0x100000001B3, 2 ** 64)
      end

    Base.encode16(<<hash::64>>, case: :lower)
  end
end
