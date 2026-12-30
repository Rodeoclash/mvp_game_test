defmodule FpsGame.SimTest do
  use ExUnit.Case, async: true
  use ExUnitProperties

  alias FpsGame.Sim

  # Centidegrees per tick allowed by the configured turn rate.
  @turn_cap 1200
  @burst_turn_cap 1800
  @ticks_per_slice 90
  @move_speed 10.5
  @burst_speed 15.75
  @max_i16 32_767

  @state_header_bytes 24
  @player_bytes 58
  @bullet_bytes 29
  @grenade_bytes 43
  @trace_player_bytes 34

  # From the throw to the blast, with the configured fuse.
  @fuse_ticks 135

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
               "sim_grenade_path" => {:fn, [:i32, :i32, :i32, :i32, :i32], [:i32]},
               "sim_bot_plan" => {:fn, [:i32, :i32, :i32, :i32, :i32, :i32, :i32, :i32], [:i32]},
               "sim_aim_ticks" => {:fn, [:i32, :i32, :i32, :i32, :f32, :f32, :f32, :f32], [:i32]},
               "sim_trails" => {:fn, [:i32, :i32, :i32], [:i32]},
               "sim_initial_state" => {:fn, [:i32, :i64], [:i32]},
               "sim_aim" => {:fn, [:i32, :i32, :i32, :i32, :i32], [:i32]},
               "sim_validate_plan" => {:fn, [:i32, :i32, :i32, :i32, :i32], [:i32]},
               "sim_burst" => {:fn, [:i32, :i32, :i32, :i32, :i32], [:i32]},
               "sim_resolve" => {:fn, [:i32, :i32, :i32, :i32], [:i32]},
               "sim_preview" => {:fn, [:i32, :i32, :i32, :i32, :i32], [:i32]},
               "sim_scores" => {:fn, [:i32, :i32], [:i32]},
               "sim_out_ptr" => {:fn, [], [:i32]},
               "sim_out_len" => {:fn, [], [:i32]}
             }
    end
  end

  describe "open/2" do
    test "accepts the configured constants" do
      assert {:ok, sim} = Sim.open(Sim.config_json(), arena())
      assert Sim.abi_version(sim) == 16
      assert Sim.ticks_per_slice(sim) == @ticks_per_slice
      assert Sim.turn_cap(sim) == @turn_cap
    end

    test "compiles the module only once" do
      [first, second] =
        for _ <- 1..2 do
          {:ok, sim} = Sim.open(Sim.config_json(), arena())
          {:ok, module} = Wasmex.module(sim.pid)
          module
        end

      # Wasmex gives every compiled module its own reference.
      assert first == second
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

    test "encodes the seed and every player", %{sim: sim} do
      seed = 0xFEDC_BA98_7654_3210
      assert {:ok, state} = Sim.initial_state(sim, 6, seed)
      assert byte_size(state) == @state_header_bytes + @player_bytes * 6
      assert <<10::little-16, 6, 0::little-32, ^seed::little-64, _rest::binary>> = state
    end

    test "needs between one player and one per spawn", %{sim: sim} do
      assert Sim.initial_state(sim, 0, 0) == {:error, :bad_player_count}
      assert Sim.initial_state(sim, 9, 0) == {:error, :bad_player_count}
    end
  end

  describe "aim/5" do
    setup :open_sim

    test "finds the level under the crosshair", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 1, 0)

      # Spawn 0 is at (-16, 0, 16), looks north and is 4 m from the west wall.
      assert {:ok, {x, y, z}} = Sim.aim(sim, state, 0, 9000)
      assert_in_delta x, -20.0, 0.001
      assert_in_delta y, 1.6, 0.001
      assert_in_delta z, 16.0, 0.001

      assert {:ok, {_x, y, z}} = Sim.aim(sim, state, 0, 0, -4500)
      assert_in_delta y, 0.0, 0.001
      assert_in_delta z, 14.4, 0.001
    end

    test "finds a point 30 m along the view into the open sky, where a zone can be", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 1, 0)
      assert {:ok, {x, y, z}} = Sim.aim(sim, state, 0, 0, 8900)
      assert_in_delta y, 1.6 + 30 * :math.sin(89 * :math.pi() / 180), 0.01

      zone = <<1, 0::16, x::little-float-32, y::little-float-32, z::little-float-32, 1.0::little-float-32>>
      assert Sim.validate_plan(sim, state, 0, plan([], zone)) == :ok
    end

    test "rejects an unknown player", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 1, 0)
      assert Sim.aim(sim, state, 1) == {:error, :bad_player_index}
    end
  end

  describe "validate_plan/4" do
    setup [:open_sim, :one_player]

    test "accepts a valid plan", %{sim: sim, state: state} do
      assert Sim.validate_plan(sim, state, 0, plan([])) == :ok
      assert Sim.validate_plan(sim, state, 0, plan([frame(forward: 1, strafe: -1, jump: 1)])) == :ok
      assert Sim.validate_plan(sim, state, 0, plan([frame(yaw: -720, pitch: 960)])) == :ok

      # A zone goes up or comes down at any tick, also one past the frames.
      whole_slice = List.duplicate(frame(forward: 1), @ticks_per_slice)

      for frames <- [[], whole_slice], tick <- [0, 40, @ticks_per_slice - 1], event <- [zone(4.0, tick), drop(tick)] do
        assert Sim.validate_plan(sim, state, 0, plan(frames, event)) == :ok
      end
    end

    test "counts a tick for frames that only turn or throw", %{sim: sim, state: state} do
      walk = List.duplicate(frame(forward: 1), @ticks_per_slice - 1)

      for frame <- [frame(yaw: 100), frame(throw: 1)] do
        assert Sim.validate_plan(sim, state, 0, plan([frame | walk])) == :ok
        assert Sim.validate_plan(sim, state, 0, plan([frame, frame([]) | walk])) == {:error, :plan_too_long}
      end
    end

    test "rejects a length that disagrees with the frame count", %{sim: sim, state: state} do
      assert Sim.validate_plan(sim, state, 0, <<>>) == {:error, :bad_plan_encoding}
      assert Sim.validate_plan(sim, state, 0, <<1::little-16, 0>>) == {:error, :bad_plan_encoding}
      assert Sim.validate_plan(sim, state, 0, plan([]) <> <<0>>) == {:error, :bad_plan_encoding}
    end

    test "rejects a plan longer than a slice", %{sim: sim, state: state} do
      plan = plan(List.duplicate(frame([]), @ticks_per_slice + 1))
      assert Sim.validate_plan(sim, state, 0, plan) == {:error, :plan_too_long}
    end

    test "rejects a zone of a radius out of range", %{sim: sim, state: state} do
      assert Sim.validate_plan(sim, state, 0, plan([], zone(0.4))) == {:error, :plan_bad_zone}
    end

    test "rejects a zone that goes up or comes down after the slice", %{sim: sim, state: state} do
      for event <- [zone(4.0, @ticks_per_slice), drop(@ticks_per_slice)] do
        assert Sim.validate_plan(sim, state, 0, plan([], event)) == {:error, :plan_no_time_for_zone}
      end
    end

    test "rejects more than one event, and unknown ones", %{sim: sim, state: state} do
      for event <- [[zone(1.0), drop(9)], [zone(1.0), zone(1.0, 9)], <<3>>, <<3, 0::16>>] do
        assert Sim.validate_plan(sim, state, 0, plan([], event)) == {:error, :bad_plan_encoding}
      end
    end

    test "rejects a second throw", %{sim: sim, state: state} do
      plan = plan([frame(throw: 1), frame(throw: 1)])
      assert Sim.validate_plan(sim, state, 0, plan) == {:error, :plan_bad_throw}
    end

    test "rejects a move outside the unit range", %{sim: sim, state: state} do
      assert Sim.validate_plan(sim, state, 0, plan([frame(forward: 2)])) == {:error, :plan_bad_move}
      assert Sim.validate_plan(sim, state, 0, plan([frame(strafe: -2)])) == {:error, :plan_bad_move}
    end

    test "rejects unknown flags", %{sim: sim, state: state} do
      assert Sim.validate_plan(sim, state, 0, plan([frame(flags: 4)])) == {:error, :plan_bad_flags}
    end

    test "rejects a turn over the cap", %{sim: sim, state: state} do
      plan = plan([frame(yaw: @turn_cap, pitch: 1)])
      assert Sim.validate_plan(sim, state, 0, plan) == {:error, :plan_turn_rate}
    end

    property "rejects any frame over the turn cap", %{sim: sim, state: state} do
      check all before <- list_of(valid_frame(), max_length: 10),
                fast <- frame_over_turn_cap(),
                rest <- list_of(valid_frame(), max_length: 10) do
        assert Sim.validate_plan(sim, state, 0, plan(before ++ [fast | rest])) == {:error, :plan_turn_rate}
      end
    end

    property "rejects any plan longer than a slice", %{sim: sim, state: state} do
      check all frames <-
                  list_of(valid_frame(),
                    min_length: @ticks_per_slice + 1,
                    max_length: 2 * @ticks_per_slice
                  ) do
        assert Sim.validate_plan(sim, state, 0, plan(frames)) == {:error, :plan_too_long}
      end
    end

    test "allows faster turns for as many frames as are banked", %{sim: sim, state: state} do
      fast = frame(yaw: @burst_turn_cap)
      assert Sim.validate_plan(sim, state, 0, plan([fast])) == {:error, :plan_turn_rate}

      # Walking leaves 24 ticks of the slice.
      state = after_slice(sim, state, plan(List.duplicate(frame(forward: 1), @ticks_per_slice - 24)))
      idle = frame([])
      assert Sim.validate_plan(sim, state, 0, plan([idle | List.duplicate(fast, 24)])) == :ok
      assert Sim.validate_plan(sim, state, 0, plan(List.duplicate(fast, 25))) == {:error, :plan_turn_rate}

      too_fast = frame(yaw: @burst_turn_cap + 1)
      assert Sim.validate_plan(sim, state, 0, plan([too_fast])) == {:error, :plan_turn_rate}
    end

    test "looks at the banked time of the given player", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 2, 0)
      busy = plan(List.duplicate(frame(forward: 1), @ticks_per_slice))
      {:ok, %{state: state}} = Sim.resolve(sim, state, [busy, plan([])])

      plan = plan([frame(yaw: @burst_turn_cap)])
      assert Sim.validate_plan(sim, state, 0, plan) == {:error, :plan_turn_rate}
      assert Sim.validate_plan(sim, state, 1, plan) == :ok
    end

    test "rejects a bad state or player", %{sim: sim, state: state} do
      assert Sim.validate_plan(sim, state, 1, plan([])) == {:error, :bad_player_index}
      assert Sim.validate_plan(sim, <<>>, 0, plan([])) == {:error, :bad_state}
    end
  end

  describe "burst/4" do
    setup [:open_sim, :one_player]

    test "tells what is left, how far the next frame may turn, and what the plan banks", %{sim: sim, state: state} do
      walk = &List.duplicate(frame(forward: 1), &1)

      normal = %{left: 0, turn_cap: @turn_cap, banks: @ticks_per_slice, speed: @move_speed}
      assert Sim.burst(sim, state, 0, plan([])) == {:ok, normal}
      assert Sim.burst(sim, state, 0, plan(walk.(20))) == {:ok, %{normal | banks: @ticks_per_slice - 20}}

      # Walking leaves 24 ticks of the slice.
      state = after_slice(sim, state, plan(walk.(@ticks_per_slice - 24)))
      burst = %{normal | left: 24, turn_cap: @burst_turn_cap, speed: @burst_speed}

      assert Sim.burst(sim, state, 0, plan([])) == {:ok, burst}

      for {plan, left, banks, speed} <- [
            {plan([frame(yaw: 900), frame(throw: 1)]), 22, @ticks_per_slice - 2, @burst_speed},
            {plan([frame([]) | walk.(10)]), 14, @ticks_per_slice - 10, @burst_speed},
            # Watching banks nothing and halves the speed.
            {plan(walk.(2), zone(4.0, 2)), 22, 0, @burst_speed / 2},
            {plan(walk.(2), zone(4.0, 12)), 22, 10, @burst_speed}
          ] do
        assert Sim.burst(sim, state, 0, plan) == {:ok, %{burst | left: left, banks: banks, speed: speed}}
      end

      assert Sim.burst(sim, state, 0, plan(walk.(24))) == {:ok, %{normal | banks: @ticks_per_slice - 24}}
    end

    test "banks nothing while the zone of the slice before is held", %{sim: sim, state: state} do
      state = after_slice(sim, state, plan([], zone(1.0)))
      half_speed = @move_speed / 2

      for frames <- [[], [frame(forward: 1)]] do
        assert {:ok, %{banks: 0, speed: ^half_speed}} = Sim.burst(sim, state, 0, plan(frames))
      end

      banks = @ticks_per_slice - 10
      assert {:ok, %{banks: ^banks}} = Sim.burst(sim, state, 0, plan([], drop(10)))
      assert {:ok, %{speed: @move_speed}} = Sim.burst(sim, state, 0, plan([], drop(0)))
    end

    test "rejects bad input", %{sim: sim, state: state} do
      assert Sim.burst(sim, state, 1, plan([])) == {:error, :bad_player_index}
      assert Sim.burst(sim, <<>>, 0, plan([])) == {:error, :bad_state}
      assert Sim.burst(sim, state, 0, <<>>) == {:error, :bad_plan_encoding}
    end
  end

  describe "resolve/3" do
    setup :open_sim

    test "returns the next state, the trace and the state hash", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 2, 0)

      assert {:ok, resolved} = Sim.resolve(sim, state, [plan([frame(forward: 1)]), plan([])])
      assert <<10::little-16, 2, 1::little-32, _rest::binary>> = resolved.state
      assert byte_size(resolved.state) == @state_header_bytes + 2 * @player_bytes

      # Each tick ends with the counts of bullets, grenades and events.
      assert <<2, @ticks_per_slice::little-16, records::binary>> = resolved.trace
      assert byte_size(records) == (2 * @trace_player_bytes + 9) * @ticks_per_slice

      assert resolved.hash == fnv1a_hex(resolved.state)
    end

    test "a watching player shoots the enemy in its zone", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 3, 1)

      # Player 2 stands 14 m in front of player 0, who has time for more hits than it takes.
      plans = [plan([], zone(1.0)), plan([]), plan([])]
      assert {:ok, resolved} = Sim.resolve(sim, state, plans)
      full_health = %{frags: 0, health: 100, alive: true}

      assert Sim.scores(sim, resolved.state) ==
               {:ok, [%{full_health | frags: 1}, full_health, full_health]}

      # It respawned away from where it stood.
      [before, now] = for state <- [state, resolved.state], do: Enum.at(players(state), 2).pos
      assert before != now
    end

    test "the trace tells where a player looks and where it aims", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 3, 1)

      # The second tick of player 0, who watches player 2 or nothing after the first.
      [aiming, idle] =
        for zone <- [zone(1.0), <<0>>] do
          frames = [frame(yaw: 300, pitch: 200)]
          {:ok, resolved} = Sim.resolve(sim, state, [plan(frames, zone), plan([]), plan([])])

          <<3, _ticks::16, _first_tick::binary-size(3 * @trace_player_bytes + 9), _pos::binary-size(12),
            yaw::little-signed-32, pitch::little-signed-32, aim_yaw::little-signed-32, aim_pitch::little-signed-32,
            _rest::binary>> = resolved.trace

          %{view: {yaw, pitch}, aim: {aim_yaw, aim_pitch}}
        end

      assert idle == %{view: {300, 200}, aim: {300, 200}}
      assert %{view: {300, 200}, aim: {0, aim_pitch}} = aiming

      # From the eye at 1.6 m down to the middle of the body at 0.9 m.
      assert_in_delta aim_pitch, -286, 2
    end

    test "a plan can turn, then throw, then walk", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 1, 0)
      turn = List.duplicate(frame(yaw: -1000), 9)
      look_up = List.duplicate(frame(pitch: 1125), 3) ++ [frame(pitch: 1125, throw: 1)]
      walk = List.duplicate(frame(forward: 1), 40)
      assert {:ok, resolved} = Sim.resolve(sim, state, [plan(turn ++ look_up ++ walk)])

      # A quarter turn to the right from north is east.
      assert [%{pos: <<x::little-float-32, _y::32, z::little-float-32>>}] = players(resolved.state)
      assert_in_delta x, -16.0 + 7.0, 0.1
      assert_in_delta z, 16.0, 0.01
      assert grenade_count(resolved.state) == 1

      # The throw is made in the 13th tick.
      {before, thrown} = Enum.split(grenade_trace(resolved.trace), 12)
      assert Enum.uniq(before) == [nil]
      assert [{:grenade, _place, ticks_left} | _] = thrown
      assert ticks_left == @fuse_ticks - 1
    end

    test "a plan can throw and place a zone", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 3, 1)
      look_up = List.duplicate(frame(pitch: 1125), 3) ++ [frame(pitch: 1125, throw: 1)]
      look_back = List.duplicate(frame(pitch: -1125), 4)
      plans = [plan(look_up ++ look_back, zone(1.0, 2)), plan([]), plan([])]

      assert {:ok, resolved} = Sim.resolve(sim, state, plans)
      assert {:ok, [%{frags: 1}, _, _]} = Sim.scores(sim, resolved.state)
      assert grenade_count(resolved.state) == 1
    end

    test "agrees with the native build on every golden slice" do
      %{"scenarios" => scenarios} = JSON.decode!(read_priv!("sim_fixtures/golden.json"))
      assert scenarios |> Enum.map(& &1["map"]) |> Enum.uniq() |> Enum.sort() == ~w(arena01 campus01 office01)

      for scenario <- scenarios do
        {:ok, sim} = Sim.open(read_priv!("sim_fixtures/config.json"), map(scenario["map"]))
        seed = String.to_integer(scenario["seed"], 16)
        {:ok, state} = Sim.initial_state(sim, scenario["player_count"], seed)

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
      {:ok, state} = Sim.initial_state(sim, 2, 0)

      plans = [
        plan(List.duplicate(frame(forward: 1, yaw: 123, pitch: -45), @ticks_per_slice)),
        plan([frame(strafe: 1, jump: 1)])
      ]

      # Work done earlier on one instance must not influence its later results.
      assert {:ok, _resolved} = Sim.resolve(other, state, Enum.reverse(plans))

      assert Sim.initial_state(other, 2, 0) == {:ok, state}
      assert {:ok, resolved} = Sim.resolve(sim, state, plans)
      assert Sim.resolve(other, state, plans) == {:ok, resolved}
    end

    test "needs exactly one plan per player", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 2, 0)

      for count <- [0, 1, 3] do
        assert Sim.resolve(sim, state, List.duplicate(plan([]), count)) ==
                 {:error, :bad_plan_encoding}
      end
    end

    test "rejects an invalid plan", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 2, 0)

      assert Sim.resolve(sim, state, [plan([]), plan([frame(flags: 4)])]) ==
               {:error, :plan_bad_flags}
    end

    test "rejects a corrupt state", %{sim: sim} do
      assert Sim.resolve(sim, <<>>, [plan([])]) == {:error, :bad_state}
    end

    property "resolves any valid plans", %{sim: sim} do
      check all player_count <- integer(1..6),
                plans <- list_of(valid_plan(), length: player_count),
                max_runs: 50 do
        {:ok, state} = Sim.initial_state(sim, player_count, 0)

        for {plan, player} <- Enum.with_index(plans) do
          assert Sim.validate_plan(sim, state, player, plan) == :ok
        end

        assert {:ok, resolved} = Sim.resolve(sim, state, plans)

        <<_header::binary-size(19), bullet_count::little-32, grenade_count, _rest::binary>> =
          resolved.state

        assert byte_size(resolved.state) ==
                 byte_size(state) + bullet_count * @bullet_bytes + grenade_count * @grenade_bytes
      end
    end
  end

  describe "grenade_path/4" do
    setup [:open_sim, :one_player]

    test "is the path of the grenade that a plan throws", %{sim: sim, state: state} do
      walk = &List.duplicate(frame(forward: 1), &1)
      turn = List.duplicate(frame(yaw: -1000), 3)
      so_far = walk.(5) ++ turn ++ [frame(pitch: 1000), frame(pitch: 1000), frame(pitch: 1000, throw: 1)]

      assert {:ok, path} = Sim.grenade_path(sim, state, 0, plan(so_far))
      assert length(path) == @fuse_ticks

      # What comes after the throw does not change it.
      whole = plan(so_far ++ [frame(yaw: 1000) | walk.(20)])
      assert Sim.grenade_path(sim, state, 0, whole) == {:ok, path}

      {:ok, first} = Sim.resolve(sim, state, [whole])
      {:ok, second} = Sim.resolve(sim, first.state, [plan([])])

      {flying, [last]} = Enum.split(path, -1)

      expected =
        for {place, tick} <- Enum.with_index(flying, 1), do: {:grenade, place, @fuse_ticks - tick}

      {before, thrown} = Enum.split(grenade_trace(first.trace) ++ grenade_trace(second.trace), 10)
      {thrown, rest} = Enum.split(thrown, @fuse_ticks)

      assert Enum.uniq(before) == [nil]
      assert thrown == expected ++ [{:blast, last}]
      assert Enum.uniq(rest) == [nil]
    end

    test "follows the view", %{sim: sim, state: state} do
      paths =
        for frame <- [frame(throw: 1), frame(pitch: 100, throw: 1), frame(yaw: 100, throw: 1)] do
          {:ok, path} = Sim.grenade_path(sim, state, 0, plan([frame]))
          List.last(path)
        end

      assert Enum.uniq(paths) == paths
    end

    test "is empty without a throw", %{sim: sim, state: state} do
      assert Sim.grenade_path(sim, state, 0, plan([frame(forward: 1)])) == {:ok, []}
    end

    test "rejects bad input", %{sim: sim, state: state} do
      assert Sim.grenade_path(sim, state, 1, plan([])) == {:error, :bad_player_index}
      assert Sim.grenade_path(sim, <<>>, 0, plan([])) == {:error, :bad_state}
      assert Sim.grenade_path(sim, state, 0, <<>>) == {:error, :bad_plan_encoding}
    end
  end

  describe "bot_plan/6" do
    setup :open_sim

    # The scenario was recorded with one bot of each of the first styles, in the order of
    # `bot_styles/0`.
    test "gives the plans of the golden bots, who remember" do
      memories = replay_bots("bots", Enum.take(Sim.bot_styles(), 5))
      refute <<>> in memories
    end

    test "gives the plans of the golden adaptive bots, who remember" do
      memories = replay_bots("adaptive", [:adaptive, :camper, :rusher, :adaptive])
      refute <<>> in memories
    end

    test "gives the plans of the golden human bots, who remember" do
      memories = replay_bots("human", [:human, :camper, :human, :adaptive])
      refute <<>> in memories
    end

    test "takes in the memory of the slice before", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 2, 0)
      assert {:ok, first} = Sim.bot_plan(sim, state, <<>>, 0, :adaptive, <<>>)
      {:ok, %{state: state, trace: trace}} = Sim.resolve(sim, state, [first.plan, plan([])])

      assert {:ok, second} = Sim.bot_plan(sim, state, trace, 0, :adaptive, first.memory)
      assert {:ok, ^second} = Sim.bot_plan(sim, state, trace, 0, :adaptive, first.memory)
      assert {:ok, forgetful} = Sim.bot_plan(sim, state, trace, 0, :adaptive, <<>>)
      assert second.memory != first.memory
      assert second.memory != forgetful.memory
      assert Sim.validate_plan(sim, state, 0, second.plan) == :ok
    end

    test "learns from the trace where someone out of its view, but in line of sight, went", %{sim: sim} do
      # Both look north, with nothing between them and 32 m from west to east.
      {:ok, state} = Sim.initial_state(sim, 2, 0)
      walk = plan(List.duplicate(frame(forward: 1), 30))
      {:ok, %{state: state, trace: trace}} = Sim.resolve(sim, state, [plan([]), walk])

      for style <- Sim.bot_styles() do
        {:ok, shown} = Sim.bot_plan(sim, state, trace, 0, style, <<>>)
        {:ok, not_shown} = Sim.bot_plan(sim, state, <<>>, 0, style, <<>>)
        assert {style, shown.memory} != {style, not_shown.memory}
      end
    end

    test "is valid on every map" do
      for map <- ~w(arena01 campus01 office01 office02) do
        {:ok, sim} = Sim.open(Sim.config_json(), map(map))
        {:ok, state} = Sim.initial_state(sim, length(Sim.bot_styles()), 0)

        for {style, player} <- Enum.with_index(Sim.bot_styles()) do
          assert {:ok, %{plan: plan}} = Sim.bot_plan(sim, state, <<>>, player, style, <<>>)
          assert {map, style, Sim.validate_plan(sim, state, player, plan)} == {map, style, :ok}
        end
      end
    end

    test "rejects bad input", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 1, 0)
      assert Sim.bot_plan(sim, state, <<>>, 1, :camper, <<>>) == {:error, :bad_player_index}
      assert Sim.bot_plan(sim, <<>>, <<>>, 0, :camper, <<>>) == {:error, :bad_state}
      assert Sim.bot_plan(sim, state, <<1>>, 0, :camper, <<>>) == {:error, :bad_trace}

      {:ok, pair} = Sim.initial_state(sim, 2, 0)
      {:ok, %{trace: trace}} = Sim.resolve(sim, pair, [plan([]), plan([])])
      assert Sim.bot_plan(sim, state, trace, 0, :camper, <<>>) == {:error, :bad_trace}
    end
  end

  describe "preview/4" do
    setup :open_sim

    test "equals resolving the solo golden scenario" do
      %{"scenarios" => scenarios} = JSON.decode!(read_priv!("sim_fixtures/golden.json"))
      %{"slices" => slices} = Enum.find(scenarios, &(&1["name"] == "solo_walk_turn_jump"))
      {:ok, sim} = Sim.open(read_priv!("sim_fixtures/config.json"), arena())
      {:ok, state} = Sim.initial_state(sim, 1, 0)

      Enum.reduce(slices, state, fn %{"plans" => [plan]}, state ->
        plan = Base.decode16!(plan, case: :lower)
        assert {:ok, resolved} = Sim.resolve(sim, state, [plan])
        assert {:ok, preview} = Sim.preview(sim, state, 0, pad_to_slice(plan, Sim.ticks_per_slice(sim)))

        # The headers differ: only resolving moves on to the next slice.
        header = &binary_part(&1, 0, @state_header_bytes)

        # Resolving also banks the time that the plan left idle.
        player = fn state ->
          <<_header::binary-size(@state_header_bytes), before::binary-size(34), _banked::16, focus_and_flags::32,
            _rest::binary>> = state

          {before, focus_and_flags}
        end

        assert header.(preview.state) == header.(state)
        assert player.(preview.state) == player.(resolved.state)
        assert preview.trace == resolved.trace
        resolved.state
      end)
    end

    test "moves only the given player", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 3, 0)

      <<before::binary-size(@state_header_bytes + @player_bytes), player::binary-size(@player_bytes), rest::binary>> =
        state

      assert {:ok, preview} = Sim.preview(sim, state, 1, plan([frame(forward: 1)]))

      assert <<^before::binary-size(@state_header_bytes + @player_bytes), moved::binary-size(@player_bytes),
               ^rest::binary>> = preview.state

      assert moved != player

      assert <<1, 1::little-16, _record::binary-size(@trace_player_bytes), 0::72>> =
               preview.trace
    end

    test "tells whether the zone is live", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 1, 0)
      quarter_turn = List.duplicate(frame(yaw: 1000), 9)

      # What the plan does by the tick after its frames has happened in the new state.
      assert {:ok, %{zone_live: true, state: watching}} = Sim.preview(sim, state, 0, plan([], zone(1.0)))
      assert {:ok, %{zone_live: true}} = Sim.preview(sim, watching, 0, plan([]))
      assert {:ok, %{zone_live: false, state: ^state}} = Sim.preview(sim, state, 0, plan([], zone(1.0, 1)))

      assert {:ok, %{zone_live: false}} = Sim.preview(sim, state, 0, plan([]))
      assert {:ok, %{zone_live: false}} = Sim.preview(sim, state, 0, plan(quarter_turn, zone(1.0)))
    end

    test "holds the zone of the slice before until the plan drops it", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 1, 0)
      state = after_slice(sim, state, plan([], zone(1.0)))
      step = [frame(forward: 1)]

      assert {:ok, %{zone_live: true}} = Sim.preview(sim, state, 0, plan(step))
      assert {:ok, %{zone_live: false}} = Sim.preview(sim, state, 0, plan(step, drop(0)))
    end

    test "rejects bad input", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 2, 0)

      assert Sim.preview(sim, state, 2, plan([])) == {:error, :bad_player_index}
      assert Sim.preview(sim, <<>>, 0, plan([])) == {:error, :bad_state}
      assert Sim.preview(sim, state, 0, plan([frame(flags: 4)])) == {:error, :plan_bad_flags}
    end
  end

  describe "scores/2" do
    setup :open_sim

    test "reads negative frags and deaths", %{sim: sim} do
      {:ok, state} = Sim.initial_state(sim, 2, 0)

      <<before::binary-size(@state_header_bytes + 24), _health::32, _frags::32, ticks_and_focus::56, _flags,
        rest::binary>> = state

      dead = <<0::little-32, -3::little-signed-32>>
      state = <<before::binary, dead::binary, ticks_and_focus::56, 0, rest::binary>>

      assert Sim.scores(sim, state) ==
               {:ok, [%{frags: -3, health: 0, alive: false}, %{frags: 0, health: 100, alive: true}]}
    end

    test "rejects a corrupt state", %{sim: sim} do
      assert Sim.scores(sim, <<>>) == {:error, :bad_state}
    end
  end

  defp open_sim(_context) do
    {:ok, sim} = Sim.open(Sim.config_json(), arena())
    %{sim: sim}
  end

  defp one_player(context) do
    {:ok, state} = Sim.initial_state(context.sim, 1, 0)
    %{state: state}
  end

  # Plays one slice with a single player.
  defp after_slice(sim, state, plan) do
    {:ok, resolved} = Sim.resolve(sim, state, [plan])
    resolved.state
  end

  # Computes every plan of a golden scenario that was recorded with bots of these styles, and
  # returns their last memories.
  defp replay_bots(name, styles) do
    %{"scenarios" => scenarios} = JSON.decode!(read_priv!("sim_fixtures/golden.json"))
    %{"slices" => slices} = scenario = Enum.find(scenarios, &(&1["name"] == name))
    {:ok, sim} = Sim.open(read_priv!("sim_fixtures/config.json"), map(scenario["map"]))
    {:ok, state} = Sim.initial_state(sim, scenario["player_count"], String.to_integer(scenario["seed"], 16))
    memories = List.duplicate(<<>>, length(styles))

    {_state, _trace, memories} =
      Enum.reduce(slices, {state, <<>>, memories}, fn slice, {state, trace, memories} ->
        {plans, memories} =
          [styles, memories]
          |> Enum.zip()
          |> Enum.with_index(fn {style, memory}, player ->
            assert {:ok, answer} = Sim.bot_plan(sim, state, trace, player, style, memory)
            {answer.plan, answer.memory}
          end)
          |> Enum.unzip()

        assert Enum.map(plans, &Base.encode16(&1, case: :lower)) == slice["plans"]
        {:ok, resolved} = Sim.resolve(sim, state, plans)
        {resolved.state, resolved.trace, memories}
      end)

    memories
  end

  defp arena, do: map("arena01")

  defp map(name), do: read_priv!("static/maps/#{name}.json")

  defp read_priv!(path) do
    :fps_game |> Application.app_dir(Path.join("priv", path)) |> File.read!()
  end

  # `event` is what the plan does with a zone, if anything.
  defp plan(frames, event \\ <<0>>) do
    IO.iodata_to_binary([<<length(frames)::little-16>>, event | frames])
  end

  # Places a zone around the place 14 m in front of spawn 0 where player 2 starts.
  defp zone(radius, tick \\ 0) do
    <<1, tick::little-16, -16.0::little-float-32, 0.9::little-float-32, 2.0::little-float-32, radius::little-float-32>>
  end

  defp drop(tick), do: <<2, tick::little-16>>

  # What happens to the only grenade of a slice in each tick: where it is and its ticks left, where
  # it goes off, or nil. Expects one player and no other events.
  defp grenade_trace(trace) do
    <<1, @ticks_per_slice::little-16, records::binary>> = trace
    grenade_ticks(records)
  end

  defp grenade_ticks(<<>>), do: []

  defp grenade_ticks(records) do
    <<_player::binary-size(@trace_player_bytes), 0::little-32, records::binary>> = records

    {grenade, records} =
      case records do
        <<1, 0, place::binary-size(12), fuse::little-signed-32, 0::little-32, rest::binary>> ->
          {{:grenade, point(place), fuse}, rest}

        <<0, 1::little-32, 4, 0, place::binary-size(12), rest::binary>> ->
          {{:blast, point(place)}, rest}

        <<0, 0::little-32, rest::binary>> ->
          {nil, rest}
      end

    [grenade | grenade_ticks(records)]
  end

  defp point(bytes) do
    <<x::little-float-32, y::little-float-32, z::little-float-32>> = bytes
    {x, y, z}
  end

  # Adds the idle frames that resolving plays after a short plan.
  defp pad_to_slice(plan, ticks) do
    <<count::little-16, 0, frames::binary>> = plan
    IO.iodata_to_binary([<<ticks::little-16, 0>>, frames | List.duplicate(frame([]), ticks - count)])
  end

  defp grenade_count(state) do
    <<_header::binary-size(@state_header_bytes - 1), count, _rest::binary>> = state
    count
  end

  defp players(state) do
    <<_version::16, count, _header::binary-size(@state_header_bytes - 3), rest::binary>> = state

    for <<pos::binary-size(12),
          _rest::binary-size(@player_bytes - 12) <-
            binary_part(rest, 0, count * @player_bytes)>> do
      %{pos: pos}
    end
  end

  defp frame(fields) do
    [forward, strafe, jump, throw, flags, yaw, pitch] =
      Enum.map([:forward, :strafe, :jump, :throw, :flags, :yaw, :pitch], &Keyword.get(fields, &1, 0))

    flags = flags + jump + 2 * throw
    <<forward::signed-8, strafe::signed-8, flags, yaw::little-signed-16, pitch::little-signed-16>>
  end

  defp valid_plan do
    one_of([
      gen all frames <- list_of(valid_frame(), max_length: @ticks_per_slice) do
        plan(frames)
      end,
      gen all before <- list_of(valid_frame(), max_length: 6),
              after_throw <- list_of(valid_frame(), max_length: 5),
              yaw <- integer(-@turn_cap..@turn_cap),
              event <- member_of([<<0>>, zone(4.0), zone(1.0, 5), drop(5)]) do
        plan(before ++ [frame(yaw: yaw, throw: 1) | after_throw], event)
      end
    ])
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
