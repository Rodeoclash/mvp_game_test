defmodule FpsGame.Rooms do
  @moduledoc """
  Rooms that players join by link to play matches in.

  A room starts in the lobby. The match starts once every player in it is ready, and when it ends
  the room is back in the lobby. Nobody can join during a match, but a player whose connection was
  lost can return to it. A room closes itself after a while without a connected human.

  Bots take the place of players. They are always connected and ready, and stay in the room when a
  match ends. A match needs at least one connected human to start, and planning never waits for a
  bot.

  Any player can choose the map in the lobby. The room keeps it from match to match.

  Every match is recorded when it ends, or when its room closes, see `FpsGame.Demos`. Its players
  and their slots stay the same throughout: one who leaves has empty plans from then on.

  A human is connected for as long as the process it joined with lives. The room sends that process
  its messages, see `t:message/0`.
  """

  alias FpsGame.Rooms.Room
  alias FpsGame.Rooms.Supervisor
  alias FpsGame.Sim

  @typedoc "A version 4 UUID."
  @type room_id :: String.t()

  @typedoc "Identifies a human player to its room. Only that player may know it."
  @type token :: String.t()

  @typedoc """
  A player's place in the order of joining, and its player index in the simulation.

  It is final once the match starts. In the lobby it changes when an earlier player leaves.
  """
  @type slot :: 0..5

  @type result :: %{
          scores: [%{slot: slot(), name: String.t(), frags: integer()}],
          winners: [slot()]
        }

  @typedoc "The name of a level, which is also that of its file in `priv/static/maps`."
  @type map_name :: String.t()

  @typedoc "The style of a bot, or `nil` for a human."
  @type bot :: Sim.bot_style() | nil

  @typedoc "`map` is the level of the next match, and `maps` are those to choose from."
  @type lobby :: %{
          phase: :lobby,
          map: map_name(),
          maps: [map_name()],
          players: [
            %{name: String.t(), bot: bot(), ready: boolean(), connected: boolean(), you: boolean()}
          ],
          min_players: pos_integer(),
          max_players: pos_integer(),
          last_result: result() | nil
        }

  @typedoc "`slot` is the receiver's own."
  @type started :: %{
          slot: slot(),
          players: [%{slot: slot(), name: String.t(), bot: bot()}],
          config_json: binary(),
          map: map_name(),
          playback_speed: number(),
          planning_seconds: number(),
          match_seconds: number()
        }

  @typedoc """
  The world after `index` slices, and how it got there.

  Planning starts `playback_ms` after this message and lasts at most `planning_ms`. A returning
  player gets the time that is left of each, so a `playback_ms` of 0 means that the trace has been
  shown already. The last slice of a match has a `planning_ms` of 0. `trace` and `hash` are `nil`
  before the first slice.
  """
  @type slice :: %{
          index: non_neg_integer(),
          state: binary(),
          trace: binary() | nil,
          hash: String.t() | nil,
          scores: [%{slot: slot(), frags: integer(), health: non_neg_integer(), alive: boolean()}],
          playback_ms: non_neg_integer(),
          planning_ms: non_neg_integer(),
          match_ms_left: non_neg_integer()
        }

  @type status :: %{ready: [slot()], connected: [slot()]}

  @typedoc """
  What a room sends to a player.

  `:lobby` follows every change in the lobby, and `:status` every change during a match.
  """
  @type message ::
          {:room, :lobby, lobby()}
          | {:room, :started, started()}
          | {:room, :slice, slice()}
          | {:room, :status, status()}
          | {:room, :finished, result()}

  @typedoc "The messages that tell a newcomer all about the room as it is now, in order."
  @type snapshot :: [message()]

  @doc """
  Opens a room. `opts` override the configuration of this module.

  All durations are in seconds and can be fractions.
  """
  @spec create(keyword()) :: {:ok, room_id()}
  def create(opts \\ []) when is_list(opts) do
    config = Keyword.validate!(opts, Application.fetch_env!(:fps_game, __MODULE__))
    room_id = generate_id()

    {:ok, _pid} =
      Supervisor.start_room(
        id: room_id,
        config: Map.new(config),
        config_json: Sim.config_json()
      )

    {:ok, room_id}
  end

  @spec exists?(room_id()) :: boolean()
  def exists?(room_id) when is_binary(room_id), do: Room.whereis(room_id) != nil

  @doc """
  Adds a player to the lobby, or returns the player that `token` belongs to.

  A returning player keeps its slot and name, but is not ready and has no plan. If it was still
  connected, `pid` takes the place of the earlier process. A new player's name gets a number if it
  is taken.

  The snapshot has also been sent to `pid`, ahead of every later message. A process that handles
  the messages of the room can ignore the returned one.
  """
  @spec join(room_id(), name :: String.t(), token() | nil, pid()) ::
          {:ok, %{token: token(), slot: slot(), snapshot: snapshot()}}
          | {:error, :not_found | :in_progress | :full | :bad_name}
  def join(room_id, name, token, pid)
      when is_binary(room_id) and is_binary(name) and (is_binary(token) or is_nil(token)) and is_pid(pid) do
    call(room_id, {:join, name, token, pid})
  end

  @doc """
  Adds a bot to the lobby, on behalf of a player.

  `style` is the name of one of `t:FpsGame.Sim.bot_style/0`. The match starts if everyone was only
  waiting for one more player.
  """
  @spec add_bot(room_id(), token(), style :: String.t()) ::
          :ok | {:error, :not_found | :unknown_player | :in_progress | :full | :bad_style}
  def add_bot(room_id, token, style) when is_binary(room_id) and is_binary(token) and is_binary(style) do
    call(room_id, {:add_bot, token, style})
  end

  @doc "Removes the bot at `index` in the lobby's list of players, on behalf of a player."
  @spec remove_bot(room_id(), token(), index :: integer()) ::
          :ok | {:error, :not_found | :unknown_player | :in_progress | :not_a_bot}
  def remove_bot(room_id, token, index) when is_binary(room_id) and is_binary(token) and is_integer(index) do
    call(room_id, {:remove_bot, token, index})
  end

  @doc "Chooses the map of the next match, on behalf of a player."
  @spec set_map(room_id(), token(), map_name()) ::
          :ok | {:error, :not_found | :unknown_player | :in_progress | :bad_map}
  def set_map(room_id, token, map) when is_binary(room_id) and is_binary(token) and is_binary(map) do
    call(room_id, {:set_map, token, map})
  end

  @doc """
  Marks a player as ready for the match, or as done planning.

  Has no effect while an action phase is being shown.
  """
  @spec set_ready(room_id(), token(), boolean()) :: :ok | {:error, :not_found | :unknown_player}
  def set_ready(room_id, token, ready?) when is_binary(room_id) and is_binary(token) and is_boolean(ready?) do
    call(room_id, {:set_ready, token, ready?})
  end

  @doc "Replaces the player's plan for this slice. An invalid plan leaves the earlier one in place."
  @spec put_plan(room_id(), token(), plan :: binary()) ::
          :ok | {:error, :not_found | :unknown_player | :not_planning | Sim.error()}
  def put_plan(room_id, token, plan) when is_binary(room_id) and is_binary(token) and is_binary(plan) do
    call(room_id, {:put_plan, token, plan})
  end

  @doc """
  Disconnects a player.

  During a match its character stays, and the player can return with its token.
  """
  @spec leave(room_id(), token()) :: :ok
  def leave(room_id, token) when is_binary(room_id) and is_binary(token) do
    case call(room_id, {:leave, token}) do
      :ok -> :ok
      {:error, :not_found} -> :ok
    end
  end

  # The room can stop at any moment, even between looking it up and its answer.
  defp call(room_id, request) do
    GenServer.call(Room.via(room_id), request)
  catch
    :exit, {reason, _call} when reason in [:noproc, :normal] -> {:error, :not_found}
  end

  defp generate_id do
    <<head::48, _version::4, middle::12, _variant::2, tail::62>> = :crypto.strong_rand_bytes(16)
    digits = Base.encode16(<<head::48, 4::4, middle::12, 2::2, tail::62>>, case: :lower)

    <<a::binary-size(8), b::binary-size(4), c::binary-size(4), d::binary-size(4), e::binary>> =
      digits

    Enum.join([a, b, c, d, e], "-")
  end
end
