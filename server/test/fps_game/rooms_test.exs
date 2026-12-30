defmodule FpsGame.RoomsTest do
  use ExUnit.Case, async: true
  use ExUnitProperties

  import FpsGame.RoomPlayer

  alias FpsGame.Demos
  alias FpsGame.Rooms
  alias FpsGame.Rooms.Room
  alias FpsGame.Sim

  # Upper bound for a message that is on its way. Nothing waits this long when tests pass.
  @timeout 5_000

  # Phases end by themselves only in the tests that shorten them, and playback takes 1 ms.
  @opts [
    planning_seconds: 60,
    match_seconds: 600,
    max_players: 6,
    min_players: 2,
    playback_speed: 1500,
    empty_room_ttl_seconds: 60,
    maps: ["arena01", "campus01"],
    map: "arena01"
  ]

  @empty_plan <<0::16, 0>>

  # Waits for a message to the player whose payload matches, and returns the payload.
  defmacrop assert_message(player, event, payload) do
    quote do
      pid = unquote(player).pid
      assert_receive {^pid, {:room, unquote(event), unquote(payload) = payload}}, @timeout
      payload
    end
  end

  describe "create/1" do
    test "opens rooms with distinct version 4 UUIDs" do
      [first, second] = for _ <- 1..2, do: create()

      assert first != second
      assert first =~ ~r/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/
      assert Rooms.exists?(first)
      assert Rooms.exists?(second)
    end

    test "uses the configuration unless told otherwise" do
      {:ok, room_id} = Rooms.create()
      close_on_exit(room_id)
      config = Application.fetch_env!(:fps_game, Rooms)

      assert %{snapshot: [{:room, :lobby, lobby}]} = join!(room_id, "Ann")
      assert lobby.max_players == config[:max_players]
      assert lobby.min_players == config[:min_players]
      assert {lobby.map, lobby.maps} == {"office02", ["office02", "office01", "campus01"]}
    end

    test "refuses unknown options" do
      assert_raise ArgumentError, fn -> Rooms.create(unknown: 1) end
    end
  end

  describe "an unknown room" do
    test "does not exist and refuses everything" do
      room_id = unknown_id()

      refute Rooms.exists?(room_id)
      assert Rooms.join(room_id, "Ann", nil, self()) == {:error, :not_found}
      assert Rooms.set_ready(room_id, "token", true) == {:error, :not_found}
      assert Rooms.put_plan(room_id, "token", @empty_plan) == {:error, :not_found}
      assert Rooms.add_bot(room_id, "token", "camper") == {:error, :not_found}
      assert Rooms.remove_bot(room_id, "token", 0) == {:error, :not_found}
      assert Rooms.set_map(room_id, "token", "arena01") == {:error, :not_found}
      assert Rooms.leave(room_id, "token") == :ok
    end
  end

  describe "the lobby" do
    test "tells everyone who is there" do
      room_id = create()
      ann = join!(room_id, "Ann")
      bob = join!(room_id, "Bob")

      assert ann.slot == 0
      assert bob.slot == 1
      assert ann.token != bob.token

      ann_line = %{name: "Ann", bot: nil, ready: false, connected: true, you: false}
      bob_line = %{name: "Bob", bot: nil, ready: false, connected: true, you: false}

      assert_message(ann, :lobby, %{players: [%{name: "Ann"}]})
      lobby = assert_message(ann, :lobby, %{players: [_ann, _bob]})
      assert lobby.players == [%{ann_line | you: true}, bob_line]
      assert %{phase: :lobby, min_players: 2, max_players: 6, last_result: nil} = lobby

      lobby = assert_message(bob, :lobby, %{players: [_ann, _bob]})
      assert lobby.players == [ann_line, %{bob_line | you: true}]
      assert bob.snapshot == [{:room, :lobby, lobby}]

      :ok = set_ready(bob)
      assert_message(ann, :lobby, %{players: [%{ready: false}, %{ready: true}]})
      :ok = set_ready(bob, false)
      assert_message(ann, :lobby, %{players: [%{ready: false}, %{ready: false}]})
    end

    test "refuses bad names" do
      room_id = create()

      for name <- ["", " \n ", String.duplicate("a", 21), <<255>>, "a\0b"] do
        assert Rooms.join(room_id, name, nil, self()) == {:error, :bad_name}
      end
    end

    test "trims names and numbers the ones that are taken" do
      room_id = create()
      longest = String.duplicate("é", 20)
      for name <- [" Ann ", "Ann", "Ann", longest], do: join!(room_id, name)
      %{snapshot: [{:room, :lobby, lobby}]} = join!(room_id, longest)

      assert Enum.map(lobby.players, & &1.name) ==
               ["Ann", "Ann 2", "Ann 3", longest, String.duplicate("é", 18) <> " 2"]
    end

    test "refuses more players than fit" do
      room_id = create(max_players: 2)
      ann = join!(room_id, "Ann")
      join!(room_id, "Bob")

      assert Rooms.join(room_id, "Cid", nil, self()) == {:error, :full}
      assert rejoin!(ann).slot == 0
    end

    test "forgets a player who leaves or loses the connection" do
      room_id = create()
      [ann, bob, cid] = for name <- ~w(Ann Bob Cid), do: join!(room_id, name)

      :ok = leave(ann)
      assert_message(cid, :lobby, %{players: [%{name: "Bob"}, %{name: "Cid"}]})
      hang_up(bob)
      assert_message(cid, :lobby, %{players: [%{name: "Cid"}]})

      assert set_ready(ann) == {:error, :unknown_player}
      assert leave(ann) == :ok
      assert join!(room_id, "Ann", ann.token).token != ann.token
    end

    test "hands a player over to the process that joins with its token" do
      room_id = create()
      ann = join!(room_id, "Ann")
      ann_again = rejoin!(ann)
      assert Map.take(ann_again, [:token, :slot]) == Map.take(ann, [:token, :slot])

      # The room no longer minds what happens to the first process.
      hang_up(ann)
      assert %{snapshot: [{:room, :lobby, lobby}]} = join!(room_id, "Bob")
      assert [%{name: "Ann", connected: true}, %{name: "Bob"}] = lobby.players
    end

    test "has no plans" do
      ann = join!(create(), "Ann")
      assert put_plan(ann, @empty_plan) == {:error, :not_planning}
    end
  end

  describe "the map" do
    test "is chosen by any player in the lobby" do
      room_id = create()
      ann = join!(room_id, "Ann")
      bob = join!(room_id, "Bob")
      assert [{:room, :lobby, %{map: "arena01", maps: ["arena01", "campus01"]}}] = bob.snapshot

      assert set_map(bob, "campus01") == :ok
      for player <- [ann, bob], do: assert_message(player, :lobby, %{map: "campus01"})

      # office01 exists, but this room does not offer it.
      for map <- ["office01", "", "../maps/arena01"], do: assert(set_map(ann, map) == {:error, :bad_map})
      assert set_map(%{ann | token: "unknown"}, "arena01") == {:error, :unknown_player}
      assert %{snapshot: [{:room, :lobby, %{map: "campus01"}}]} = join!(room_id, "Cid")
    end

    test "is that of the match and stays after it" do
      room_id = create(match_seconds: 0)
      [ann, bob] = players = for name <- ~w(Ann Bob), do: join!(room_id, name)
      :ok = set_map(ann, "campus01")
      Enum.each(players, &set_ready/1)

      assert_message(bob, :started, %{map: "campus01"})
      %{state: state} = assert_message(bob, :slice, %{index: 0})
      assert {:ok, ^state} = Sim.initial_state(open_sim("campus01"), 2, seed(state))
      assert set_map(ann, "arena01") == {:error, :in_progress}
      assert [{:room, :started, %{map: "campus01"}} | _] = rejoin!(bob).snapshot

      play(players, [@empty_plan, @empty_plan])
      assert_message(ann, :lobby, %{last_result: %{}, map: "campus01"})
      assert set_map(ann, "arena01") == :ok
    end
  end

  describe "starting a match" do
    test "needs the minimum number of players, all of them ready" do
      room_id = create()
      ann = join!(room_id, "Ann")
      :ok = set_ready(ann)

      # Joining is only possible as long as the match has not started.
      bob = join!(room_id, "Bob")
      cid = join!(room_id, "Cid")
      :ok = set_ready(bob)
      dan = join!(room_id, "Dan")

      # The ones who are not ready do not hold up the others by leaving.
      :ok = leave(cid)
      hang_up(dan)

      for {player, slot} <- [{ann, 0}, {bob, 1}] do
        started = assert_message(player, :started, %{slot: ^slot})
        assert started.players == [%{slot: 0, name: "Ann", bot: nil}, %{slot: 1, name: "Bob", bot: nil}]
        assert started.config_json == Sim.config_json()
        assert Map.take(started, [:map, :playback_speed]) == Map.new(Keyword.take(@opts, [:map, :playback_speed]))
        assert %{planning_seconds: 60, match_seconds: 600} = started
      end
    end

    test "gives everyone the initial state" do
      [ann, bob] = start_match(create(), 2)
      slice = assert_message(ann, :slice, %{index: 0})

      assert %{trace: nil, hash: nil, playback_ms: 0} = slice
      assert slice.planning_ms in 1..60_000
      assert slice.match_ms_left in 1..600_000
      full_health = %{frags: 0, health: 100, alive: true}
      assert slice.scores == [Map.put(full_health, :slot, 0), Map.put(full_health, :slot, 1)]

      assert %{state: state} = assert_message(bob, :slice, %{index: 0})
      assert state == slice.state
      assert {:ok, ^state} = Sim.initial_state(open_sim(), 2, seed(state))
      assert_message(ann, :status, %{ready: [], connected: [0, 1]})
    end
  end

  describe "a match" do
    test "refuses newcomers" do
      room_id = create()
      start_match(room_id, 2)

      assert Rooms.join(room_id, "Cid", nil, self()) == {:error, :in_progress}
      assert Rooms.join(room_id, "Cid", "unknown", self()) == {:error, :in_progress}
    end

    test "resolves once everyone is ready" do
      [ann, bob] = players = start_match(create(), 2)
      %{state: state} = assert_message(ann, :slice, %{index: 0})
      plans = [walk(10), walk(20)]
      submit(players, plans)

      :ok = set_ready(ann)
      assert_message(bob, :status, %{ready: [0]})
      :ok = set_ready(ann, false)
      assert_message(bob, :status, %{ready: []})
      :ok = set_ready(bob)
      status = assert_message(ann, :status, %{ready: [1]})
      assert status == %{ready: [1], connected: [0, 1]}
      :ok = set_ready(ann)

      slice = assert_message(ann, :slice, %{index: 1})
      assert {:ok, resolved} = Sim.resolve(open_sim(), state, plans)
      assert Map.take(slice, [:state, :trace, :hash]) == resolved
      assert slice.playback_ms <= 1
      assert slice.planning_ms == 60_000

      # Everyone sees the same, and starts the next slice unready.
      assert Map.take(assert_message(bob, :slice, %{index: 1}), [:state, :trace, :hash]) == resolved
      assert_message(bob, :status, %{ready: [], connected: [0, 1]})
    end

    test "forgets the plans of the slice before" do
      [ann, bob] = players = start_match(create(), 2)
      %{state: state} = play(players, [walk(10), walk(10)])

      # The first player plans nothing this time.
      submit([bob], [walk(20)])
      Enum.each(players, &set_ready/1)
      slice = assert_message(ann, :slice, %{index: 2})
      assert slice.hash == resolve_hash(state, [@empty_plan, walk(20)])
    end

    test "resolves the latest valid drafts when the time is up" do
      [ann, _bob] = start_match(create(planning_seconds: 0.5), 2)
      %{state: state} = assert_message(ann, :slice, %{index: 0})
      :ok = put_plan(ann, walk(10))
      :ok = put_plan(ann, walk(20))

      slice = assert_message(ann, :slice, %{index: 1})
      assert slice.hash == resolve_hash(state, [walk(20), @empty_plan])
    end

    test "refuses an invalid draft and keeps the one before" do
      [ann, bob] = start_match(create(), 2)
      %{state: state} = assert_message(ann, :slice, %{index: 0})

      :ok = put_plan(ann, walk(10))
      assert put_plan(ann, <<>>) == {:error, :bad_plan_encoding}
      assert put_plan(ann, walk(91)) == {:error, :plan_too_long}
      assert put_plan(%{ann | token: "unknown"}, walk(1)) == {:error, :unknown_player}
      Enum.each([ann, bob], &set_ready/1)

      slice = assert_message(ann, :slice, %{index: 1})
      assert slice.hash == resolve_hash(state, [walk(10), @empty_plan])
    end

    test "checks a draft against the time that its player has banked" do
      [ann, bob] = players = start_match(create(), 2)
      fast_turn = encode_plan([frame(0, 1800)])
      assert put_plan(ann, fast_turn) == {:error, :plan_turn_rate}

      # Only the first player leaves time unused.
      %{state: state} = play(players, [@empty_plan, walk(90)])
      submit([ann], [fast_turn])
      assert put_plan(bob, fast_turn) == {:error, :plan_turn_rate}
      Enum.each(players, &set_ready/1)

      slice = assert_message(ann, :slice, %{index: 2})
      assert slice.hash == resolve_hash(state, [fast_turn, @empty_plan])
    end

    test "gives a thrower the next grenade two slices after the slice of the throw" do
      players = start_match(create(), 2)
      throw_plan = encode_plan([<<0, 0, 2, 0::32>>])

      # A throw in every slice. The grenade stays listed until its owner can throw again.
      counts = for _ <- 1..6, do: grenade_count(play(players, [throw_plan, @empty_plan]).state)
      assert counts == [1, 1, 0, 1, 1, 0]
    end

    test "takes neither plans nor ready marks during playback" do
      [ann, bob] = start_match(create(playback_speed: 0.01), 2)
      Enum.each([ann, bob], &set_ready/1)
      assert_message(ann, :slice, %{index: 1})

      assert put_plan(ann, walk(1)) == {:error, :not_planning}
      assert set_ready(ann) == :ok
      {:room, :status, status} = List.last(rejoin!(bob).snapshot)
      assert status.ready == []
    end

    test "goes on without a disconnected player, who stands still" do
      [ann, bob, cid] = start_match(create(), 3)
      %{state: state} = assert_message(ann, :slice, %{index: 0})
      submit([ann, bob, cid], [walk(10), walk(20), walk(30)])

      # Being the last who is not ready, the third player ends the phase by disappearing.
      :ok = set_ready(ann)
      :ok = leave(bob)
      assert_message(ann, :status, %{ready: [0], connected: [0, 2]})
      hang_up(cid)

      first = assert_message(ann, :slice, %{index: 1})
      assert first.hash == resolve_hash(state, [walk(10), @empty_plan, @empty_plan])
      assert_message(ann, :status, %{ready: [], connected: [0]})

      second = play([ann], [walk(10)])
      assert second.hash == resolve_hash(first.state, [walk(10), @empty_plan, @empty_plan])
    end

    test "gives a returning player its slot and a snapshot" do
      [ann, bob] = players = start_match(create(), 2)
      slice = play(players, [walk(10), walk(10)])
      hang_up(bob)
      assert_message(ann, :status, %{connected: [0]})

      bob = rejoin!(bob)
      assert bob.slot == 1
      assert_message(ann, :status, %{connected: [0, 1]})

      assert [{:room, :started, started}, {:room, :slice, now}, {:room, :status, status}] =
               bob.snapshot

      assert %{slot: 1, players: [_ann, %{slot: 1, name: "Player 1"}]} = started
      assert Map.take(now, [:index, :state, :trace, :hash]) == Map.take(slice, [:index, :state, :trace, :hash])
      assert status == %{ready: [], connected: [0, 1]}

      # The same went to its new process.
      assert_message(bob, :started, ^started)
      assert_message(bob, :slice, ^now)
      assert_message(bob, :status, ^status)

      assert %{index: 2} = play([ann, bob], [walk(1), walk(1)])
    end

    test "tells a returning player how much of the playback is left" do
      # Playback takes 100 s.
      [ann, bob] = start_match(create(playback_speed: 0.01), 2)
      Enum.each([ann, bob], &set_ready/1)
      assert %{playback_ms: total} = assert_message(bob, :slice, %{index: 1})
      hang_up(bob)

      assert [_started, {:room, :slice, slice}, _status] = rejoin!(bob).snapshot
      assert slice.playback_ms in 1..total
      assert slice.planning_ms == 60_000
    end

    test "goes on while nobody is connected" do
      players = start_match(create(planning_seconds: 0.005), 2)
      Enum.each(players, &leave/1)

      await(fn ->
        ann = rejoin!(hd(players))
        [_started, {:room, :slice, slice}, _status] = ann.snapshot
        :ok = leave(ann)
        slice.index >= 3
      end)
    end

    test "gives every slice the hash that replaying the seed and the plans gives" do
      players = start_match(create(), 3)
      %{state: state} = assert_message(hd(players), :slice, %{index: 0})
      sim = open_sim()
      assert {:ok, ^state} = Sim.initial_state(sim, 3, seed(state))

      Enum.reduce(1..4, state, fn index, state ->
        plans = for slot <- 0..2, do: turn_and_walk(10 * index + slot)
        slice = play(players, plans)
        assert {:ok, resolved} = Sim.resolve(sim, state, plans)
        assert {slice.index, slice.hash} == {index, resolved.hash}
        resolved.state
      end)
    end

    property "never tells anyone a plan" do
      check all player_count <- integer(2..4),
                plans <- list_of(plan(), length: player_count),
                max_runs: 15 do
        room_id = create()
        players = start_match(room_id, player_count)
        play(players, plans)
        Enum.each(players, &rejoin!/1)
        messages = received_messages()

        assert Enum.any?(messages, &match?({_pid, {:room, :slice, %{index: 1}}}, &1))

        for message <- messages, bytes = :erlang.term_to_binary(message), plan <- plans do
          assert :binary.match(bytes, plan) == :nomatch
        end

        for {_pid, {:room, :status, status}} <- messages do
          assert status |> Map.keys() |> Enum.sort() == [:connected, :ready]
        end

        close(room_id)
      end
    end
  end

  describe "the end of a match" do
    test "comes after the first slice past the deadline" do
      [ann, bob] = players = start_match(create(match_seconds: 0.3), 2)

      last =
        1
        |> Stream.iterate(&(&1 + 1))
        |> Enum.find_value(fn index ->
          submit(players, [@empty_plan, @empty_plan])
          Enum.each(players, &set_ready/1)
          slice = assert_message(ann, :slice, %{index: ^index})
          assert slice.planning_ms == 0 or slice.match_ms_left in 1..300
          if slice.planning_ms == 0, do: slice
        end)

      assert last.match_ms_left == 0
      assert last.trace

      result = assert_message(ann, :finished, %{})
      assert result.winners == [0, 1]
      assert_message(bob, :finished, ^result)
    end

    test "names the players with the most frags" do
      players = start_match(create(match_seconds: 0), 3)

      # The third player stands 14 m in front of the first, who watches that place.
      assert %{index: 1} = play(players, [watch_spawn_2(), @empty_plan, @empty_plan])

      result = assert_message(hd(players), :finished, %{})
      assert result.winners == [0]

      assert result.scores == [
               %{slot: 0, name: "Player 0", frags: 1},
               %{slot: 1, name: "Player 1", frags: 0},
               %{slot: 2, name: "Player 2", frags: 0}
             ]
    end

    test "returns the connected players to the lobby" do
      room_id = create(match_seconds: 0)
      [ann, bob, cid] = start_match(room_id, 3)
      hang_up(bob)
      assert_message(ann, :status, %{connected: [0, 2]})
      play([ann, cid], [@empty_plan, @empty_plan])

      result = assert_message(cid, :finished, %{})
      assert [_, %{name: "Player 1"}, _] = result.scores
      lobby = assert_message(cid, :lobby, %{last_result: %{}})
      assert lobby.last_result == result

      assert lobby.players == [
               %{name: "Player 0", bot: nil, ready: false, connected: true, you: false},
               %{name: "Player 2", bot: nil, ready: false, connected: true, you: true}
             ]

      # The room is open to newcomers and can play again.
      assert %{slot: 2, snapshot: [{:room, :lobby, %{last_result: ^result}}]} =
               dan = join!(room_id, "Dan")

      Enum.each([ann, cid, dan], &set_ready/1)
      assert_message(cid, :started, %{slot: 1})
      assert_message(cid, :slice, %{index: 0})
    end

    test "closes the simulation" do
      room_id = create(match_seconds: 0)
      [ann | _] = players = start_match(room_id, 2)
      monitor = Process.monitor(simulation(room_id))

      play(players, [@empty_plan, @empty_plan])
      assert_receive {:DOWN, ^monitor, :process, _pid, :normal}, @timeout
      assert_message(ann, :finished, %{})
      assert Rooms.exists?(room_id)
    end
  end

  describe "bots in the lobby" do
    test "are listed as connected and ready" do
      room_id = create()
      ann = join!(room_id, "Ann")
      join!(room_id, "Bot Sieger")

      for style <- ~w(camper rusher strafer camper), do: assert(add_bot(ann, style) == :ok)
      lobby = assert_message(ann, :lobby, %{players: [_, _, _, _, _, _]})

      assert Enum.map(lobby.players, &{&1.name, &1.bot}) == [
               {"Ann", nil},
               {"Bot Sieger", nil},
               {"Bot Camper", :camper},
               {"Bot Rusher", :rusher},
               {"Bot Strafer", :strafer},
               {"Bot Camper 2", :camper}
             ]

      for %{bot: bot} = player when bot != nil <- lobby.players do
        assert %{ready: true, connected: true, you: false} = player
      end

      assert add_bot(ann, "peeker") == {:error, :full}
      assert Rooms.join(room_id, "Cid", nil, self()) == {:error, :full}
    end

    test "number their names past those of humans" do
      room_id = create()
      ann = join!(room_id, "Bot Sieger")
      :ok = add_bot(ann, "sieger")
      assert_message(ann, :lobby, %{players: [%{name: "Bot Sieger"}, %{name: "Bot Sieger 2"}]})
    end

    test "are not mistaken for a newcomer without a token" do
      room_id = create()
      :ok = room_id |> join!("Ann") |> add_bot("camper")
      assert %{slot: 2} = join!(room_id, "Bob")
    end

    test "are only added in a known style" do
      ann = join!(create(), "Ann")
      for style <- ["", "Camper", "sleeper"], do: assert(add_bot(ann, style) == {:error, :bad_style})
    end

    test "are removed by their place in the list" do
      room_id = create()
      ann = join!(room_id, "Ann")
      :ok = add_bot(ann, "camper")
      :ok = add_bot(ann, "rusher")
      bob = join!(room_id, "Bob")

      for index <- [-1, 0, 3, 4], do: assert(remove_bot(ann, index) == {:error, :not_a_bot})
      assert remove_bot(bob, 1) == :ok
      assert_message(bob, :lobby, %{players: [%{name: "Ann"}, %{name: "Bot Rusher"}, %{name: "Bob", you: true}]})
    end

    test "are the business of the room's players only" do
      room_id = create()
      ann = join!(room_id, "Ann")
      :ok = add_bot(ann, "camper")
      :ok = leave(ann)

      assert add_bot(ann, "camper") == {:error, :unknown_player}
      assert remove_bot(ann, 0) == {:error, :unknown_player}
      assert %{slot: 1, snapshot: [{:room, :lobby, lobby}]} = join!(room_id, "Bob")
      assert [%{name: "Bot Camper"}, %{name: "Bob"}] = lobby.players
    end

    test "start no match without a human" do
      room_id = create()
      ann = join!(room_id, "Ann")
      bob = join!(room_id, "Bob")
      for _ <- 1..2, do: :ok = add_bot(ann, "camper")
      :ok = leave(ann)
      :ok = leave(bob)

      assert %{snapshot: [{:room, :lobby, _lobby}]} = join!(room_id, "Cid")
    end

    test "do not keep an empty room open" do
      room_id = create(empty_room_ttl_seconds: 0.02)
      ann = join!(room_id, "Ann")
      room = Process.monitor(Room.whereis(room_id))
      :ok = add_bot(ann, "camper")
      :ok = leave(ann)
      assert_receive {:DOWN, ^room, :process, _pid, :normal}, @timeout
    end
  end

  describe "a match with bots" do
    test "starts with one human who is ready" do
      ann = join!(create(map: "office01"), "Ann")
      :ok = add_bot(ann, "rusher")
      :ok = set_ready(ann)

      started = assert_message(ann, :started, %{slot: 0})
      assert started.players == [%{slot: 0, name: "Ann", bot: nil}, %{slot: 1, name: "Bot Rusher", bot: :rusher}]
      status = assert_message(ann, :status, %{})
      assert status == %{ready: [1], connected: [0, 1]}

      assert add_bot(ann, "camper") == {:error, :in_progress}
      assert remove_bot(ann, 1) == {:error, :in_progress}
    end

    test "starts when a bot is the last one missing" do
      ann = join!(create(), "Ann")
      :ok = set_ready(ann)
      :ok = add_bot(ann, "camper")
      assert_message(ann, :started, %{slot: 0})
    end

    test "resolves with the plans of the core once the humans are ready" do
      room_id = create(map: "office01")
      ann = join!(room_id, "Ann")
      :ok = add_bot(ann, "rusher")
      bob = join!(room_id, "Bob")
      Enum.each([ann, bob], &set_ready/1)
      %{state: state} = assert_message(ann, :slice, %{index: 0})
      sim = open_sim("office01")

      Enum.reduce(1..3, {state, <<>>, <<>>}, fn index, {state, trace, memory} ->
        {:ok, bot} = Sim.bot_plan(sim, state, trace, 1, :rusher, memory)
        slice = play([ann, bob], [walk(10), walk(20)])
        {:ok, resolved} = Sim.resolve(sim, state, [walk(10), bot.plan, walk(20)])
        assert {slice.index, slice.hash} == {index, resolved.hash}
        assert_message(bob, :status, %{ready: [1], connected: [0, 1, 2]})
        {resolved.state, resolved.trace, bot.memory}
      end)
    end

    test "lets a bot keep its memory until the match ends" do
      room_id = create(map: "office01", match_seconds: 2)
      ann = join!(room_id, "Ann")
      :ok = add_bot(ann, "camper")
      :ok = add_bot(ann, "adaptive")
      :ok = set_ready(ann)
      %{state: state} = assert_message(ann, :slice, %{index: 0})
      assert bot_memories(room_id) == %{}
      sim = open_sim("office01")

      # One more slice than it takes to pass on a memory.
      Enum.reduce(1..3, {state, <<>>, <<>>, <<>>}, fn index, {state, trace, camper_memory, adaptive_memory} ->
        {:ok, camper} = Sim.bot_plan(sim, state, trace, 1, :camper, camper_memory)
        {:ok, adaptive} = Sim.bot_plan(sim, state, trace, 2, :adaptive, adaptive_memory)
        slice = play([ann], [walk(10)])
        {:ok, resolved} = Sim.resolve(sim, state, [walk(10), camper.plan, adaptive.plan])
        assert {slice.index, slice.hash} == {index, resolved.hash}
        assert camper.memory != <<>>
        refute adaptive.memory in [<<>>, adaptive_memory]
        assert bot_memories(room_id) == %{1 => camper.memory, 2 => adaptive.memory}
        {resolved.state, resolved.trace, camper.memory, adaptive.memory}
      end)

      play_to_the_end(ann, 4)
      assert_message(ann, :lobby, %{last_result: %{}})
      :ok = set_ready(ann)
      assert_message(ann, :slice, %{index: 0})
      assert bot_memories(room_id) == %{}
    end

    test "has an adaptive bot find and kill a human who stands idle on the campus" do
      ann = join!(create(map: "campus01"), "Ann")
      :ok = add_bot(ann, "adaptive")
      :ok = set_ready(ann)
      assert_message(ann, :slice, %{index: 0})

      # The bot has to search for the human first.
      scores =
        1..200
        |> Stream.map(fn _index -> play([ann], [@empty_plan]).scores end)
        |> Enum.find(fn [_ann, bot] -> bot.frags > 0 end)

      assert [%{frags: 0}, %{frags: 1}] = scores
    end

    test "is fought by the bots while the human stands idle" do
      room_id = create(map: "office01", match_seconds: 2)
      ann = join!(room_id, "Ann")
      styles = ~w(camper rusher strafer peeker adaptive)
      for style <- styles, do: :ok = add_bot(ann, style)
      :ok = set_ready(ann)

      last = play_to_the_end(ann)
      result = assert_message(ann, :finished, %{})
      assert Enum.any?(result.scores, &(&1.frags > 0))
      assert Enum.map(result.scores, & &1.frags) == Enum.map(last.scores, & &1.frags)

      # The bots are ready for the next match.
      lobby = assert_message(ann, :lobby, %{last_result: %{}})
      assert [%{name: "Ann", ready: false} | bots] = lobby.players

      assert Enum.map(bots, &{Atom.to_string(&1.bot), &1.ready, &1.connected}) ==
               for(style <- styles, do: {style, true, true})

      :ok = set_ready(ann)
      assert_message(ann, :slice, %{index: 0})
    end

    test "ends in an empty room when the human is gone" do
      room_id = create(empty_room_ttl_seconds: 0.02)
      ann = join!(room_id, "Ann")
      :ok = add_bot(ann, "camper")
      :ok = set_ready(ann)
      room = Process.monitor(Room.whereis(room_id))
      hang_up(ann)
      assert_receive {:DOWN, ^room, :process, _pid, :normal}, @timeout
    end
  end

  describe "an empty room" do
    test "stops when nobody ever joins" do
      room_id = create(empty_room_ttl_seconds: 0.02)
      await(fn -> not Rooms.exists?(room_id) end)
      assert Rooms.join(room_id, "Ann", nil, self()) == {:error, :not_found}
    end

    test "stops during a match, together with its simulation" do
      room_id = create(empty_room_ttl_seconds: 0.2)
      [ann, bob] = start_match(room_id, 2)
      room = Process.monitor(Room.whereis(room_id))
      simulation = Process.monitor(simulation(room_id))

      :ok = leave(ann)
      hang_up(bob)
      assert_receive {:DOWN, ^room, :process, _pid, :normal}, @timeout
      assert_receive {:DOWN, ^simulation, :process, _pid, :normal}, @timeout
      refute Rooms.exists?(room_id)
    end

    test "stays open if someone returns in time" do
      room_id = create(empty_room_ttl_seconds: 0.2)
      [ann, bob] = start_match(room_id, 2)
      room = Process.monitor(Room.whereis(room_id))

      Enum.each([ann, bob], &leave/1)
      rejoin!(ann)
      refute_receive {:DOWN, ^room, :process, _pid, _reason}, 250
      assert Rooms.exists?(room_id)
    end
  end

  describe "the demo of a match" do
    @describetag :tmp_dir

    test "gives its hashes when it is resolved again", %{tmp_dir: dir} do
      room_id = create(map: "office01", match_seconds: 1, demo_dir: dir)
      ann = join!(room_id, "Ann")
      bob = join!(room_id, "Bob")
      :ok = add_bot(ann, "adaptive")
      Enum.each([ann, bob], &set_ready/1)
      hashes = play_until_over([ann, bob], [walk(10), turn_and_walk(20)])
      result = assert_message(ann, :finished, %{})

      # It is there by the time that the players see the result.
      demo = read_demo(dir, room_id, 1)
      assert demo["map"] == "office01"
      assert demo["config"] == JSON.decode!(Sim.config_json())

      assert demo["players"] == [
               %{"slot" => 0, "kind" => "human", "style" => nil},
               %{"slot" => 1, "kind" => "human", "style" => nil},
               %{"slot" => 2, "kind" => "bot", "style" => "adaptive"}
             ]

      assert Enum.map(demo["slices"], & &1["hash"]) == hashes
      assert hd(hd(demo["slices"])["plans"]) == Base.encode16(walk(10), case: :lower)
      assert replay(demo) == hashes

      assert [%{players: players, slice_count: slice_count}] = Demos.list(dir)
      assert slice_count == length(hashes)
      assert Enum.map(players, & &1.frags) == Enum.map(result.scores, & &1.frags)
      assert Enum.map(players, & &1.style) == [nil, nil, "adaptive"]
    end

    test "has empty plans for those who leave, and the next match has its own", %{tmp_dir: dir} do
      room_id = create(match_seconds: 0, demo_dir: dir)
      [ann, bob, _cid] = players = start_match(room_id, 3)
      for player <- players, do: :ok = put_plan(player, walk(10))
      :ok = leave(bob)
      Enum.each(players -- [bob], &set_ready/1)
      assert_message(ann, :lobby, %{last_result: %{}})

      # Only two players are left for this one.
      Enum.each(players -- [bob], &set_ready/1)
      assert_message(ann, :finished, %{})
      play(players -- [bob], [@empty_plan, @empty_plan])
      assert_message(ann, :finished, %{})

      walk = Base.encode16(walk(10), case: :lower)
      assert [%{"plans" => [^walk, "000000", ^walk]}] = read_demo(dir, room_id, 1)["slices"]
      assert [%{"plans" => ["000000", "000000"]}] = read_demo(dir, room_id, 2)["slices"]
    end

    test "is written when everyone has left and the room closes", %{tmp_dir: dir} do
      room_id = create(empty_room_ttl_seconds: 0.02, demo_dir: dir)
      [ann, bob] = players = start_match(room_id, 2)
      %{hash: hash} = play(players, [walk(10), walk(20)])
      room = Process.monitor(Room.whereis(room_id))
      Enum.each([ann, bob], &leave/1)
      assert_receive {:DOWN, ^room, :process, _pid, :normal}, @timeout

      demo = read_demo(dir, room_id, 1)
      assert [%{"hash" => ^hash}] = demo["slices"]
      assert replay(demo) == [hash]
    end

    test "is not written without a slice", %{tmp_dir: dir} do
      lobby_id = create(empty_room_ttl_seconds: 0.02, demo_dir: dir)
      match_id = create(empty_room_ttl_seconds: 0.02, demo_dir: dir)
      players = [join!(lobby_id, "Ann") | start_match(match_id, 2)]
      rooms = for room_id <- [lobby_id, match_id], do: Process.monitor(Room.whereis(room_id))
      Enum.each(players, &leave/1)
      for room <- rooms, do: assert_receive({:DOWN, ^room, :process, _pid, :normal}, @timeout)

      assert File.ls!(dir) == []
    end

    test "that cannot be written does not end the room", %{tmp_dir: dir} do
      file = Path.join(dir, "file")
      File.write!(file, "")
      room_id = create(match_seconds: 0, demo_dir: file)
      players = start_match(room_id, 2)

      log =
        ExUnit.CaptureLog.capture_log(fn ->
          play(players, [@empty_plan, @empty_plan])
          assert_message(hd(players), :lobby, %{last_result: %{}})
        end)

      assert log =~ "Demo #{room_id}-1 was not written"
    end
  end

  test "a room survives messages it does not know" do
    room_id = create()

    log =
      ExUnit.CaptureLog.capture_log(fn ->
        send(Room.whereis(room_id), :unknown)
        join!(room_id, "Ann")
      end)

    assert log =~ "unexpected message: :unknown"
  end

  ## Rooms

  defp create(opts \\ []) do
    {:ok, room_id} = Rooms.create(Keyword.merge(@opts, opts))
    close_on_exit(room_id)
    room_id
  end

  defp close_on_exit(room_id), do: on_exit(fn -> close(room_id) end)

  defp close(room_id) do
    if pid = Room.whereis(room_id) do
      DynamicSupervisor.terminate_child(FpsGame.Rooms.DynamicSupervisor, pid)
    end
  end

  defp unknown_id do
    room_id = create()
    close(room_id)
    room_id
  end

  defp simulation(room_id) do
    :sys.get_state(Room.whereis(room_id)).match.sim.pid
  end

  defp start_match(room_id, player_count) do
    players = for slot <- 0..(player_count - 1), do: join!(room_id, "Player #{slot}")
    Enum.each(players, &set_ready/1)
    players
  end

  # Plays one slice and returns what the first player is told about it.
  defp play(players, plans) do
    submit(players, plans)
    [first | _] = players
    index = current_index(first) + 1
    Enum.each(players, &set_ready/1)
    assert_message(first, :slice, %{index: ^index})
  end

  # Lets the only human of a match stand idle until the match ends. `index` is that of the next slice.
  # Returns the last one.
  defp play_to_the_end(human, index \\ 1) do
    submit([human], [@empty_plan])
    :ok = set_ready(human)
    slice = assert_message(human, :slice, %{index: ^index})
    if slice.planning_ms == 0, do: slice, else: play_to_the_end(human, index + 1)
  end

  # Repeats these plans until the match ends, and returns the hash of every slice.
  defp play_until_over(players, plans) do
    slice = play(players, plans)
    if slice.planning_ms == 0, do: [slice.hash], else: [slice.hash | play_until_over(players, plans)]
  end

  defp read_demo(dir, room_id, number) do
    {:ok, path} = Demos.fetch_path(dir, "#{room_id}-#{number}")
    path |> File.read!() |> JSON.decode!()
  end

  # The hashes that the seed and the plans of a demo give.
  defp replay(demo) do
    map = Application.app_dir(:fps_game, "priv/static/maps/#{demo["map"]}.json")
    {:ok, sim} = Sim.open(JSON.encode!(demo["config"]), File.read!(map))
    assert Sim.abi_version(sim) == demo["abi_version"]
    {:ok, state} = Sim.initial_state(sim, length(demo["players"]), String.to_integer(demo["seed"]))

    {hashes, _state} =
      Enum.map_reduce(demo["slices"], state, fn %{"plans" => plans}, state ->
        {:ok, resolved} = Sim.resolve(sim, state, Enum.map(plans, &Base.decode16!(&1, case: :lower)))
        {resolved.hash, resolved.state}
      end)

    hashes
  end

  defp bot_memories(room_id) do
    :sys.get_state(Room.whereis(room_id)).match.bot_memories
  end

  defp current_index(player) do
    :sys.get_state(Room.whereis(player.room_id)).match.index
  end

  # Nothing announces the end of playback, so the first plan may have to be sent more than once.
  defp submit(players, plans) do
    for {player, plan} <- Enum.zip(players, plans) do
      await(fn -> put_plan(player, plan) == :ok end)
    end
  end

  defp await(condition, deadline \\ System.monotonic_time(:millisecond) + @timeout) do
    cond do
      condition.() ->
        :ok

      System.monotonic_time(:millisecond) > deadline ->
        flunk("the condition did not come true")

      true ->
        Process.sleep(1)
        await(condition, deadline)
    end
  end

  defp received_messages do
    receive do
      message -> [message | received_messages()]
    after
      0 -> []
    end
  end

  ## Simulation

  defp open_sim(map \\ "arena01") do
    path = Application.app_dir(:fps_game, "priv/static/maps/#{map}.json")
    {:ok, sim} = Sim.open(Sim.config_json(), File.read!(path))
    sim
  end

  defp resolve_hash(state, plans) do
    {:ok, resolved} = Sim.resolve(open_sim(), state, plans)
    resolved.hash
  end

  defp seed(state) do
    <<_version::16, _count, _index::32, seed::little-64, _rest::binary>> = state
    seed
  end

  defp walk(ticks), do: encode_plan(List.duplicate(frame(1, 0), ticks))

  defp turn_and_walk(ticks), do: encode_plan(List.duplicate(frame(1, 5 * ticks), ticks))

  defp watch_spawn_2 do
    <<0::16, 1, 0::little-16, 90::little-16, 0, -16.0::little-float-32, 0.9::little-float-32, 2.0::little-float-32,
      1.0::little-float-32>>
  end

  defp plan do
    gen all yaws <- list_of(integer(1..600), min_length: 5, max_length: 60) do
      encode_plan(Enum.map(yaws, &frame(1, &1)))
    end
  end

  defp encode_plan(frames), do: IO.iodata_to_binary([<<length(frames)::little-16, 0>> | frames])

  defp frame(forward, yaw), do: <<forward::signed-8, 0, 0, yaw::little-signed-16, 0::16>>

  defp grenade_count(state) do
    <<_header::binary-size(23), count, _rest::binary>> = state
    count
  end
end
