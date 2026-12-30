defmodule FpsGame.Rooms.Room do
  @moduledoc false

  # One room. It sequences the phases and tells the players about them; the simulation decides what
  # happens in the game.
  #
  # Phases: lobby -> planning -> action -> planning -> ... -> action -> lobby.

  use GenServer, restart: :temporary

  alias FpsGame.Demos
  alias FpsGame.Rooms.Player
  alias FpsGame.Sim

  require Logger

  # `players` is in slot order. `map` is the name of the level. `match` is nil in the lobby.
  # `match_count` includes the current match. `empty_timer` runs while no human is connected.
  @enforce_keys [:id, :config, :config_json, :map, :playback_ms]
  defstruct @enforce_keys ++
              [
                :match,
                :last_result,
                :phase_timer,
                :empty_timer,
                phase: :lobby,
                players: [],
                match_count: 0
              ]

  @spec start_link(keyword()) :: GenServer.on_start()
  def start_link(opts) when is_list(opts) do
    GenServer.start_link(__MODULE__, opts, name: via(Keyword.fetch!(opts, :id)))
  end

  @spec via(room_id :: String.t()) :: GenServer.name()
  def via(room_id) when is_binary(room_id) do
    {:via, Registry, {FpsGame.Rooms.Registry, room_id}}
  end

  @spec whereis(room_id :: String.t()) :: pid() | nil
  def whereis(room_id) when is_binary(room_id), do: GenServer.whereis(via(room_id))

  @impl true
  def init(opts) do
    config = Keyword.fetch!(opts, :config)
    config_json = Keyword.fetch!(opts, :config_json)
    %{"action_seconds" => action_seconds} = JSON.decode!(config_json)

    room = %__MODULE__{
      id: Keyword.fetch!(opts, :id),
      config: config,
      config_json: config_json,
      map: config.map,
      playback_ms: to_ms(action_seconds / config.playback_speed)
    }

    {:ok, watch_occupancy(room)}
  end

  @impl true
  def handle_call({:join, name, token, pid}, _from, room) do
    case admit(room, name, token) do
      {:ok, room, slot} ->
        room = room |> update_player(slot, &Player.connect(&1, pid)) |> watch_occupancy()
        snapshot = snapshot(room, slot)

        broadcast(room, fn
          ^slot -> snapshot
          other -> [change(room, other)]
        end)

        reply = %{token: Enum.at(room.players, slot).token, slot: slot, snapshot: snapshot}
        {:reply, {:ok, reply}, room}

      {:error, error} ->
        {:reply, {:error, error}, room}
    end
  end

  def handle_call({:set_ready, token, ready?}, _from, room) do
    case fetch_slot(room, token) do
      {:ok, _slot} when room.phase == :action ->
        {:reply, :ok, room}

      {:ok, slot} ->
        room = update_player(room, slot, &%{&1 | ready: ready?})
        broadcast_change(room)
        {:reply, :ok, advance_if_ready(room)}

      {:error, error} ->
        {:reply, {:error, error}, room}
    end
  end

  def handle_call({:put_plan, token, plan}, _from, room) do
    with {:ok, slot} <- fetch_slot(room, token),
         :ok <- check_planning(room),
         :ok <- Sim.validate_plan(room.match.sim, room.match.resolved.state, slot, plan) do
      {:reply, :ok, update_player(room, slot, &%{&1 | plan: plan})}
    else
      {:error, error} -> {:reply, {:error, error}, room}
    end
  end

  def handle_call({:add_bot, token, style}, _from, room) do
    with {:ok, _slot} <- fetch_slot(room, token),
         {:ok, room, _slot} <- add_player(room, &Player.new_bot(style, &1)) do
      broadcast_change(room)
      {:reply, :ok, advance_if_ready(room)}
    else
      {:error, error} -> {:reply, {:error, error}, room}
    end
  end

  def handle_call({:remove_bot, token, index}, _from, room) do
    with {:ok, _slot} <- fetch_slot(room, token),
         :ok <- check_lobby(room),
         :ok <- check_bot(room, index) do
      room = %{room | players: List.delete_at(room.players, index)}
      broadcast_change(room)
      {:reply, :ok, room}
    else
      {:error, error} -> {:reply, {:error, error}, room}
    end
  end

  def handle_call({:set_map, token, map}, _from, room) do
    with {:ok, _slot} <- fetch_slot(room, token),
         :ok <- check_lobby(room),
         :ok <- check_map(room, map) do
      room = %{room | map: map}
      broadcast_change(room)
      {:reply, :ok, room}
    else
      {:error, error} -> {:reply, {:error, error}, room}
    end
  end

  def handle_call({:leave, token}, _from, room) do
    case fetch_slot(room, token) do
      {:ok, slot} -> {:reply, :ok, disconnect(room, slot)}
      {:error, :unknown_player} -> {:reply, :ok, room}
    end
  end

  # A timer that was replaced can still have its message in the mailbox.
  @impl true
  def handle_info({:timeout, timer, :phase}, room) do
    if timer == room.phase_timer, do: {:noreply, end_phase(room)}, else: {:noreply, room}
  end

  def handle_info({:timeout, timer, :empty}, room) do
    if timer == room.empty_timer do
      if room.match, do: close_match(room)
      {:stop, :normal, room}
    else
      {:noreply, room}
    end
  end

  def handle_info({:DOWN, monitor, :process, _pid, _reason}, room) do
    slot = Enum.find_index(room.players, &(&1.monitor == monitor))
    {:noreply, disconnect(room, slot)}
  end

  def handle_info(message, room) do
    Logger.warning("Room received an unexpected message: #{inspect(message)}")
    {:noreply, room}
  end

  ## Players

  defp admit(room, name, token) do
    case fetch_slot(room, token) do
      {:ok, slot} -> {:ok, room, slot}
      {:error, :unknown_player} -> add_player(room, &Player.new(name, &1))
    end
  end

  # `new` gets the names that are taken.
  defp add_player(room, new) do
    slot = length(room.players)

    cond do
      room.phase != :lobby ->
        {:error, :in_progress}

      slot >= room.config.max_players ->
        {:error, :full}

      true ->
        with {:ok, player} <- new.(Enum.map(room.players, & &1.name)) do
          {:ok, %{room | players: room.players ++ [player]}, slot}
        end
    end
  end

  # The lobby forgets the player. A match keeps its slot, and its character stands still.
  defp disconnect(room, slot) do
    room = update_player(room, slot, &Player.disconnect/1)

    room =
      if room.phase == :lobby,
        do: %{room | players: List.delete_at(room.players, slot)},
        else: room

    broadcast_change(room)
    room |> watch_occupancy() |> advance_if_ready()
  end

  # A newcomer has no token, and neither has a bot.
  defp fetch_slot(_room, nil), do: {:error, :unknown_player}

  defp fetch_slot(room, token) do
    case Enum.find_index(room.players, &(&1.token == token)) do
      nil -> {:error, :unknown_player}
      slot -> {:ok, slot}
    end
  end

  defp update_player(room, slot, fun) do
    %{room | players: List.update_at(room.players, slot, fun)}
  end

  defp watch_occupancy(room) do
    occupied? = Enum.any?(room.players, &Player.present?/1)

    cond do
      occupied? and room.empty_timer != nil ->
        :erlang.cancel_timer(room.empty_timer)
        %{room | empty_timer: nil}

      not occupied? and room.empty_timer == nil ->
        ttl_ms = to_ms(room.config.empty_room_ttl_seconds)
        %{room | empty_timer: :erlang.start_timer(ttl_ms, self(), :empty)}

      true ->
        room
    end
  end

  ## Phases

  defp advance_if_ready(room) do
    connected = Enum.filter(room.players, &Player.connected?/1)
    all_ready? = Enum.any?(connected, &Player.present?/1) and Enum.all?(connected, & &1.ready)

    cond do
      not all_ready? -> room
      room.phase == :lobby and length(connected) >= room.config.min_players -> start_match(room)
      room.phase == :planning -> resolve(room)
      true -> room
    end
  end

  defp end_phase(room) do
    case room.phase do
      :planning -> resolve(room)
      :action when room.match.last_slice? -> finish_match(room)
      :action -> start_phase(room, :planning, planning_ms(room))
    end
  end

  defp start_phase(room, phase, duration_ms) do
    if room.phase_timer, do: :erlang.cancel_timer(room.phase_timer)
    timer = :erlang.start_timer(duration_ms, self(), :phase)
    %{room | phase: phase, phase_timer: timer}
  end

  defp start_match(room) do
    seed = :binary.decode_unsigned(:crypto.strong_rand_bytes(8))
    {:ok, sim} = Sim.open(room.config_json, read_map!(room.map))
    {:ok, state} = Sim.initial_state(sim, length(room.players), seed)
    {:ok, scores} = Sim.scores(sim, state)

    match = %{
      sim: sim,
      seed: seed,
      index: 0,
      resolved: %{state: state, trace: nil, hash: nil},
      scores: scores,
      # By slot, for the bots that have made a plan.
      bot_memories: %{},
      # What a demo needs of each slice, the latest first.
      slices: [],
      deadline: now_ms() + to_ms(room.config.match_seconds),
      last_slice?: false
    }

    room =
      start_phase(
        %{
          room
          | match: match,
            match_count: room.match_count + 1,
            players: Enum.map(room.players, &Player.reset/1)
        },
        :planning,
        planning_ms(room)
      )

    broadcast(room, &snapshot(room, &1))
    room
  end

  defp resolve(room) do
    {plans, match} =
      room.players
      |> Enum.with_index()
      |> Enum.map_reduce(room.match, fn {player, slot}, match -> plan(match, player, slot) end)

    room = %{room | players: Enum.map(room.players, &Player.reset/1)}

    case Sim.resolve(match.sim, match.resolved.state, plans) do
      {:ok, resolved} ->
        {:ok, scores} = Sim.scores(match.sim, resolved.state)

        match = %{
          match
          | index: match.index + 1,
            resolved: resolved,
            scores: scores,
            slices: [recorded_slice(plans, resolved) | match.slices],
            last_slice?: now_ms() >= match.deadline
        }

        room = start_phase(%{room | match: match}, :action, room.playback_ms)
        broadcast(room, &[slice(room, &1), change(room, &1)])
        room

      {:error, error} ->
        Logger.error("Match ended early, slice #{match.index} did not resolve: #{inspect(error)}")
        finish_match(room)
    end
  end

  defp plan(match, player, slot) do
    if player.bot do
      %{state: state, trace: trace} = match.resolved
      memory = Map.get(match.bot_memories, slot, <<>>)

      {:ok, %{plan: plan, memory: memory}} =
        Sim.bot_plan(match.sim, state, trace || <<>>, slot, player.bot, memory)

      {plan, put_in(match.bot_memories[slot], memory)}
    else
      {player.plan || Sim.empty_plan(), match}
    end
  end

  defp finish_match(room) do
    :erlang.cancel_timer(room.phase_timer)
    close_match(room)
    result = result(room)
    broadcast(room, fn _slot -> [{:room, :finished, result}] end)

    room = %{
      room
      | phase: :lobby,
        phase_timer: nil,
        match: nil,
        last_result: result,
        players: Enum.filter(room.players, &Player.connected?/1)
    }

    broadcast_change(room)
    room
  end

  # Only an abnormal exit of the room would take the linked simulation down with it.
  defp close_match(room) do
    if room.match.slices != [], do: record_demo(room)
    Sim.close(room.match.sim)
  end

  # A demo that cannot be written is no reason to end the room.
  defp record_demo(room) do
    match = room.match

    recording = %{
      id: "#{room.id}-#{room.match_count}",
      build: room.config.build,
      abi_version: Sim.abi_version(match.sim),
      state_version: Sim.state_version(match.resolved.state),
      map: room.map,
      config_json: room.config_json,
      seed: match.seed,
      players: for({player, score} <- Enum.zip(room.players, match.scores), do: %{style: player.bot, frags: score.frags}),
      slices: Enum.reverse(match.slices)
    }

    case Demos.record(room.config.demo_dir, recording) do
      :ok -> :ok
      {:error, error} -> Logger.error("Demo #{recording.id} was not written: #{inspect(error)}")
    end
  end

  # Encoded right away: a bot's plan is a part of a larger binary, which it would keep in memory.
  defp recorded_slice(plans, resolved) do
    %{plans: Enum.map(plans, &Base.encode16(&1, case: :lower)), hash: resolved.hash}
  end

  defp result(room) do
    top_frags = room.match.scores |> Enum.map(& &1.frags) |> Enum.max()

    scores =
      for {%{slot: slot, name: name}, score} <- Enum.zip(roster(room), room.match.scores) do
        %{slot: slot, name: name, frags: score.frags}
      end

    %{scores: scores, winners: for(%{slot: slot, frags: ^top_frags} <- scores, do: slot)}
  end

  defp check_lobby(room) do
    if room.phase == :lobby, do: :ok, else: {:error, :in_progress}
  end

  defp check_bot(room, index) do
    players = Enum.with_index(room.players)
    bot? = Enum.any?(players, &match?({%{bot: bot}, ^index} when bot != nil, &1))
    if bot?, do: :ok, else: {:error, :not_a_bot}
  end

  defp check_map(room, map) do
    if map in room.config.maps, do: :ok, else: {:error, :bad_map}
  end

  defp check_planning(room) do
    if room.phase == :planning, do: :ok, else: {:error, :not_planning}
  end

  ## Messages. None may ever contain a plan.

  # Sends every connected player the messages that `fun` returns for its slot.
  defp broadcast(room, fun) do
    for {%{pid: pid}, slot} when pid != nil <- Enum.with_index(room.players),
        message <- fun.(slot) do
      send(pid, message)
    end

    :ok
  end

  defp broadcast_change(room), do: broadcast(room, &[change(room, &1)])

  defp snapshot(room, slot) do
    case room.phase do
      :lobby -> [change(room, slot)]
      _match -> [started(room, slot), slice(room, slot), change(room, slot)]
    end
  end

  # Who is here and who is ready.
  defp change(room, slot) do
    case room.phase do
      :lobby -> lobby(room, slot)
      _match -> status(room)
    end
  end

  defp lobby(room, slot) do
    players =
      for {player, index} <- Enum.with_index(room.players) do
        %{
          name: player.name,
          bot: player.bot,
          ready: player.ready,
          connected: Player.connected?(player),
          you: index == slot
        }
      end

    {:room, :lobby,
     %{
       phase: :lobby,
       map: room.map,
       maps: room.config.maps,
       players: players,
       min_players: room.config.min_players,
       max_players: room.config.max_players,
       last_result: room.last_result
     }}
  end

  defp started(room, slot) do
    settings = Map.take(room.config, [:playback_speed, :planning_seconds, :match_seconds])

    {:room, :started,
     Map.merge(settings, %{
       slot: slot,
       players: roster(room),
       config_json: room.config_json,
       map: room.map
     })}
  end

  defp slice(room, slot) do
    match = room.match
    phase_ms_left = :erlang.read_timer(room.phase_timer) || 0

    {playback_ms, planning_ms} =
      case room.phase do
        :planning -> {0, phase_ms_left}
        :action when match.last_slice? -> {phase_ms_left, 0}
        :action -> {phase_ms_left, planning_ms(room)}
      end

    scores = for {score, slot} <- Enum.with_index(match.scores), do: Map.put(score, :slot, slot)

    {:room, :slice,
     slot
     |> payload_for(match.resolved)
     |> Map.merge(%{
       index: match.index,
       scores: scores,
       playback_ms: playback_ms,
       planning_ms: planning_ms,
       match_ms_left: max(match.deadline - now_ms(), 0)
     })}
  end

  # The part of the world that a player gets to see, which for now is all of it.
  defp payload_for(_slot, resolved), do: resolved

  defp status(room) do
    players = Enum.with_index(room.players)

    {:room, :status,
     %{
       ready: for({%{ready: true}, slot} <- players, do: slot),
       connected: for({player, slot} <- players, Player.connected?(player), do: slot)
     }}
  end

  defp roster(room) do
    for {player, slot} <- Enum.with_index(room.players) do
      %{slot: slot, name: player.name, bot: player.bot}
    end
  end

  defp read_map!(name) do
    :fps_game |> Application.app_dir("priv/static/maps/#{name}.json") |> File.read!()
  end

  ## Time

  defp planning_ms(room), do: to_ms(room.config.planning_seconds)

  defp to_ms(seconds), do: round(seconds * 1000)

  defp now_ms, do: System.monotonic_time(:millisecond)
end
