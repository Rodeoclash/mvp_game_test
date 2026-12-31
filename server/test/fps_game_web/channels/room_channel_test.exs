defmodule FpsGameWeb.RoomChannelTest do
  use FpsGameWeb.ChannelCase, async: true

  alias FpsGame.Sim
  alias FpsGameWeb.UserSocket
  alias Phoenix.Socket.Message
  alias Phoenix.Socket.Reply

  # Upper bound for a message that is on its way. Nothing waits this long when tests pass.
  @timeout 5_000

  # Waits for an event to one client whose payload matches, and returns the payload. All clients
  # of a test share its mailbox.
  defmacrop assert_event(client, event, payload) do
    quote do
      join_ref = unquote(client).join_ref
      assert_receive %Message{join_ref: ^join_ref, event: unquote(event), payload: unquote(payload) = payload}, @timeout
      payload
    end
  end

  describe "joining" do
    test "gives a token and a slot, then the lobby" do
      room_id = create_room()
      {:ok, %{token: token, slot: 0}, ann} = join_room(room_id, %{name: "Ann", token: nil})
      {:ok, %{token: other_token, slot: 1}, bob} = join_room(room_id, %{name: "Bob"})

      assert is_binary(token)
      assert token != other_token
      assert_event(ann, "lobby", %{players: [%{name: "Ann", you: true}]})
      assert_event(ann, "lobby", %{players: [%{you: true}, %{name: "Bob", you: false}]})
      assert_event(bob, "lobby", %{players: [%{you: false}, %{you: true}]})
    end

    test "is refused with a reason" do
      room_id = create_room(max_players: 2)
      assert join_room(room_id, %{name: " "}) == {:error, %{reason: :bad_name}}
      assert join_room(room_id, %{}) == {:error, %{reason: :bad_name}}

      clients = for name <- ~w(Ann Bob), do: join_room!(room_id, name)
      assert join_room(room_id, %{name: "Cid"}) == {:error, %{reason: :full}}

      Enum.each(clients, &ready/1)
      assert join_room(room_id, %{name: "Cid"}) == {:error, %{reason: :in_progress}}

      close_room(room_id)
      assert join_room(room_id, %{name: "Cid"}) == {:error, %{reason: :not_found}}
    end

    test "sends the reply ahead of the events over a real socket" do
      # What the transport does, with the messages in the order it gets them.
      state = connect_transport()
      room_id = create_room()
      join = Jason.encode!(["1", "1", "room:" <> room_id, "phx_join", %{name: "Ann"}])
      {:reply, :ok, {:text, reply}, state} = UserSocket.handle_in({join, opcode: :text}, state)
      assert ["1", "1", _topic, "phx_reply", %{"status" => "ok", "response" => response}] = decode(reply)
      assert %{"slot" => 0, "token" => _token} = response

      assert_receive {:socket_push, :text, _data} = message, @timeout
      {:push, {:text, event}, _state} = UserSocket.handle_info(message, state)
      assert ["1", nil, _topic, "lobby", %{"phase" => "lobby"}] = decode(event)
    end
  end

  describe "a match" do
    test "is played by two clients" do
      [ann, bob] = clients = start_match(create_room())
      plans = [walk(10), walk(20)]

      for {client, slot} <- Enum.with_index(clients) do
        started = assert_event(client, "started", %{slot: ^slot})
        assert Base.decode64!(started.config_b64) == Sim.config_json()
        assert started.map == "office02"
        assert started.map_path == "/maps/office02.json"
      end

      %{state_b64: before} = assert_event(ann, "slice", %{index: 0, trace_b64: nil, hash: nil})
      assert_event(bob, "slice", %{index: 0, state_b64: ^before})

      for {client, plan} <- Enum.zip(clients, plans), do: assert_ok(plan(client, plan))
      ready(ann)
      assert_event(bob, "status", %{ready: [0]})
      ready(bob)

      {:ok, resolved} = Sim.resolve(open_sim(), Base.decode64!(before), plans)
      hash = resolved.hash

      for client <- clients do
        slice = assert_event(client, "slice", %{index: 1, hash: ^hash})
        assert Base.decode64!(slice.state_b64) == resolved.state
        assert Base.decode64!(slice.trace_b64) == resolved.trace
        assert_event(client, "status", %{ready: [], connected: [0, 1]})
      end
    end

    test "sends no event with a plan in it" do
      room_id = create_room()
      clients = start_match(room_id)
      plans = [walk(10), walk(20)]

      for {client, plan} <- Enum.zip(clients, plans), do: assert_ok(plan(client, plan))
      Enum.each(clients, &ready/1)
      returned = for client <- clients, do: join_room!(room_id, "ignored", client.assigns.token)

      # The room has sent everything by now. A channel that answers has passed it on.
      for client <- clients ++ returned, do: :sys.get_state(client.channel_pid)
      {:messages, messages} = Process.info(self(), :messages)
      events = for %Message{} = message <- messages, do: message
      assert Enum.any?(events, &match?(%{event: "slice", payload: %{index: 1}}, &1))

      for %{payload: payload} <- events, plan <- plans do
        for binary <- binaries(payload), do: assert(:binary.match(binary, plan) == :nomatch)
      end
    end

    test "refuses invalid plans with the name of the error" do
      [ann, _bob] = start_match(create_room())

      assert_error(plan(ann, walk(91)), :plan_too_long)
      assert_error(plan(ann, <<>>), :bad_plan_encoding)
      assert_error(push(ann, "plan", %{plan: "not Base64!"}), :bad_plan_encoding)
    end

    test "takes no plans in the lobby" do
      ann = join_room!(create_room(), "Ann")
      assert_error(plan(ann, walk(1)), :not_planning)
    end

    test "lets a player back in with its token" do
      room_id = create_room()
      [ann, bob] = start_match(room_id)
      Process.unlink(bob.channel_pid)
      :ok = close(bob)
      assert_event(ann, "status", %{connected: [0]})

      assert {:ok, %{slot: 1, token: token}, bob_again} =
               join_room(room_id, %{name: "ignored", token: bob.assigns.token})

      assert token == bob.assigns.token
      assert_event(bob_again, "started", %{slot: 1})
      assert_event(bob_again, "slice", %{index: 0})
      assert_event(bob_again, "status", %{connected: [0, 1]})
      assert_event(ann, "status", %{connected: [0, 1]})
    end

    test "ends with the result and the lobby" do
      [ann, bob] = start_match(create_room(match_seconds: 0))
      Enum.each([ann, bob], &ready/1)

      assert_event(bob, "slice", %{index: 1, planning_ms: 0})
      result = assert_event(bob, "finished", %{winners: [0, 1]})
      assert_event(bob, "lobby", %{last_result: ^result})
    end
  end

  describe "bots" do
    test "are added and removed in the lobby" do
      ann = join_room!(create_room(max_players: 2), "Ann")

      assert_ok(push(ann, "add_bot", %{style: "peeker"}))
      %{players: players} = assert_event(ann, "lobby", %{players: [_ann, _bot]})

      assert players == [
               %{name: "Ann", bot: nil, ready: false, connected: true, you: true},
               %{name: "Bot Peeker", bot: :peeker, ready: true, connected: true, you: false}
             ]

      assert_error(push(ann, "add_bot", %{style: "rusher"}), :full)
      assert_error(push(ann, "remove_bot", %{index: 0}), :not_a_bot)
      assert_ok(push(ann, "remove_bot", %{index: 1}))
      assert_ok(push(ann, "add_bot", %{style: "human"}))
      assert_event(ann, "lobby", %{players: [_ann, %{name: "Bot Human", bot: :human}]})
      assert_ok(push(ann, "remove_bot", %{index: 1}))
      assert_error(push(ann, "add_bot", %{style: "sleeper"}), :bad_style)
    end

    test "play against a single client" do
      ann = join_room!(create_room(), "Ann")
      assert_ok(push(ann, "add_bot", %{style: "rusher"}))
      ready(ann)

      %{players: players} = assert_event(ann, "started", %{slot: 0})

      assert players == [
               %{slot: 0, name: "Ann", bot: nil},
               %{slot: 1, name: "Bot Rusher", bot: :rusher}
             ]

      assert_event(ann, "status", %{ready: [1], connected: [0, 1]})
      assert_error(push(ann, "add_bot", %{style: "rusher"}), :in_progress)
      assert_error(push(ann, "remove_bot", %{index: 1}), :in_progress)
      ready(ann)
      assert_event(ann, "slice", %{index: 1})
    end
  end

  describe "the map" do
    test "is chosen in the lobby and loaded from the path of the match" do
      room_id = create_room()
      [ann, bob] = for name <- ~w(Ann Bob), do: join_room!(room_id, name)
      assert_event(bob, "lobby", %{map: "office02", maps: ["office02", "office01", "campus01"]})

      assert_ok(push(ann, "set_map", %{map: "campus01"}))
      for client <- [ann, bob], do: assert_event(client, "lobby", %{map: "campus01"})
      # The arena exists, but not for rooms.
      assert_error(push(ann, "set_map", %{map: "arena01"}), :bad_map)

      Enum.each([ann, bob], &ready/1)
      started = assert_event(bob, "started", %{map: "campus01"})
      response = Phoenix.ConnTest.dispatch(Phoenix.ConnTest.build_conn(), @endpoint, :get, started.map_path)
      assert %{"name" => "campus01"} = response |> Phoenix.ConnTest.response(200) |> JSON.decode!()

      assert_error(push(ann, "set_map", %{map: "office01"}), :in_progress)
      returned = join_room!(room_id, "ignored", bob.assigns.token)
      assert_event(returned, "started", ^started)
    end
  end

  test "leaving closes the channel and frees the place" do
    room_id = create_room()
    [ann, bob] = for name <- ~w(Ann Bob), do: join_room!(room_id, name)
    assert_event(bob, "lobby", %{players: [_ann, _bob]})
    monitor = Process.monitor(ann.channel_pid)

    assert_ok(push(ann, "leave"))
    assert_receive {:DOWN, ^monitor, :process, _pid, :normal}, @timeout
    assert_event(bob, "lobby", %{players: [%{name: "Bob"}]})
  end

  test "a room that is gone is reported" do
    room_id = create_room()
    ann = join_room!(room_id, "Ann")
    close_room(room_id)
    assert_error(push(ann, "ready", %{ready: true}), :not_found)
  end

  ## Clients

  defp join_room(room_id, params) do
    {:ok, socket} = connect(UserSocket, %{})
    join(socket, "room:" <> room_id, params)
  end

  defp join_room!(room_id, name, token \\ nil) do
    {:ok, _reply, client} = join_room(room_id, %{name: name, token: token})
    client
  end

  defp start_match(room_id) do
    clients = for name <- ~w(Ann Bob), do: join_room!(room_id, name)
    Enum.each(clients, &ready/1)
    clients
  end

  defp ready(client), do: assert_ok(push(client, "ready", %{ready: true}))

  defp plan(client, plan), do: push(client, "plan", %{plan: Base.encode64(plan)})

  defp assert_ok(ref), do: assert_receive(%Reply{ref: ^ref, status: :ok}, @timeout)

  defp assert_error(ref, reason) do
    assert_receive %Reply{ref: ^ref, status: :error, payload: %{reason: ^reason}}, @timeout
  end

  # Every string in a payload, and what it stands for if it is Base64.
  defp binaries(value) do
    case value do
      %{} -> value |> Map.values() |> Enum.flat_map(&binaries/1)
      [_ | _] -> Enum.flat_map(value, &binaries/1)
      <<_::binary>> -> [value | value |> Base.decode64() |> decoded()]
      _other -> []
    end
  end

  defp decoded({:ok, binary}), do: [binary]
  defp decoded(:error), do: []

  ## Transport

  defp connect_transport do
    {:ok, state} =
      UserSocket.connect(%{
        endpoint: @endpoint,
        transport: :websocket,
        options: [serializer: [{Phoenix.Socket.V2.JSONSerializer, "~> 2.0.0"}]],
        params: %{"vsn" => "2.0.0"},
        connect_info: %{}
      })

    {:ok, state} = UserSocket.init(state)
    state
  end

  defp decode(frame), do: frame |> IO.iodata_to_binary() |> JSON.decode!()

  ## Simulation

  defp open_sim do
    path = Application.app_dir(:fps_game, "priv/static/maps/office02.json")
    {:ok, sim} = Sim.open(Sim.config_json(), File.read!(path))
    sim
  end

  defp walk(ticks) do
    frame = <<1, 0, 0, 0::16, 0::16>>
    IO.iodata_to_binary([<<ticks::little-16, 0::40>> | List.duplicate(frame, ticks)])
  end
end
