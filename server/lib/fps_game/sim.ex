defmodule FpsGame.Sim do
  @moduledoc """
  Runs the simulation core.

  States, plans and traces are opaque binaries. Store them and pass them back unchanged.

  A simulation handles one call at a time. Give each process that needs one its own instance.
  """

  alias FpsGame.Sim.Compiled
  alias Wasmex.Memory

  @errors %{
    1 => :not_initialised,
    2 => :bad_config,
    3 => :bad_map,
    4 => :bad_state,
    5 => :bad_plan_encoding,
    6 => :bad_player_count,
    7 => :plan_too_long,
    8 => :plan_bad_move,
    9 => :plan_bad_flags,
    10 => :plan_turn_rate,
    11 => :bad_player_index,
    12 => :plan_bad_zone,
    13 => :plan_over_budget,
    14 => :plan_bad_throw,
    15 => :bad_bot_style
  }

  # In the order of their numbers in the compiled module.
  @bot_styles [:camper, :rusher, :strafer, :peeker, :sieger, :adaptive]

  # Stands for the lack of a turn cap.
  @no_cap 0xFFFF_FFFF

  @enforce_keys [:pid, :store, :memory]
  defstruct @enforce_keys

  @type t :: %__MODULE__{
          pid: pid(),
          store: Wasmex.StoreOrCaller.t(),
          memory: Memory.t()
        }

  @type error ::
          :not_initialised
          | :bad_config
          | :bad_map
          | :bad_state
          | :bad_plan_encoding
          | :bad_player_count
          | :plan_too_long
          | :plan_bad_move
          | :plan_bad_flags
          | :plan_turn_rate
          | :bad_player_index
          | :plan_bad_zone
          | :plan_over_budget
          | :plan_bad_throw
          | :bad_bot_style

  @typedoc "The outcome of one slice. `hash` is the state hash as 16 lowercase hex digits."
  @type resolved :: %{state: binary(), trace: binary(), hash: String.t()}

  @typedoc """
  The outcome of a preview. `trace` covers only the previewed player. `zone_live` tells whether the
  plan's zone is live in `state`.
  """
  @type previewed :: %{state: binary(), trace: binary(), zone_live: boolean()}

  @typedoc "One player's line of the scoreboard."
  @type score :: %{frags: integer(), health: non_neg_integer(), alive: boolean()}

  @typedoc "All randomness of a match follows from its seed."
  @type seed :: 0..0xFFFF_FFFF_FFFF_FFFF

  @typedoc "A place in the world, as x, y and z in metres. Y is up."
  @type point :: {float(), float(), float()}

  @typedoc "How a bot plays."
  @type bot_style :: :camper | :rusher | :strafer | :peeker | :sieger | :adaptive

  @typedoc """
  What a bot has learned in a match, as an opaque binary. A new bot has an empty one.

  Only an adaptive bot ever learns anything.
  """
  @type bot_memory :: binary()

  @typedoc """
  What a plan so far makes of the time that its player has banked, and how far its next frame may
  turn, in hundredths of a degree.

    * `left`, the banked ticks that it has not spent
    * `turn_cap`, for a next frame that walks or jumps
    * `standing_turn_cap`, for one that does neither, which only has a cap in the air
    * `banks`, the ticks it would bank for the next slice if nothing were added
  """
  @type burst :: %{
          left: non_neg_integer(),
          turn_cap: non_neg_integer(),
          standing_turn_cap: non_neg_integer() | :infinity,
          banks: non_neg_integer()
        }

  @doc "Path of the compiled simulation module, the same file the browser loads."
  @spec wasm_path() :: Path.t()
  def wasm_path, do: Application.app_dir(:fps_game, "priv/static/sim/sim.wasm")

  @doc "The configured game constants, encoded for `open/2`."
  @spec config_json() :: binary()
  def config_json do
    :fps_game
    |> Application.fetch_env!(__MODULE__)
    |> Keyword.fetch!(:constants)
    |> Map.new()
    |> JSON.encode!()
  end

  @doc """
  Starts a simulation for one config and map, linked to the calling process.

  Release it with `close/1`. It does not stop by itself when the caller exits normally.
  """
  @spec open(config_json :: binary(), map_json :: binary()) :: {:ok, t()} | {:error, error()}
  def open(config_json, map_json) when is_binary(config_json) and is_binary(map_json) do
    %{store: store} = instance = Compiled.new_instance()
    {:ok, pid} = Wasmex.start_link(instance)
    {:ok, memory} = Wasmex.memory(pid)
    sim = %__MODULE__{pid: pid, store: store, memory: memory}

    case call_with_inputs(sim, "sim_init", [config_json, map_json]) do
      :ok ->
        {:ok, sim}

      {:error, error} ->
        close(sim)
        {:error, error}
    end
  end

  @doc "Stops the simulation and releases its memory."
  @spec close(t()) :: :ok
  def close(%__MODULE__{} = sim), do: GenServer.stop(sim.pid)

  @doc "Version of the interface implemented by the compiled module."
  @spec abi_version(t()) :: non_neg_integer()
  def abi_version(%__MODULE__{} = sim), do: call_returning!(sim, "sim_abi_version", [])

  @doc """
  Ticks in one slice.

  A plan can have more frames than that, as those that only turn or throw take no tick.
  """
  @spec ticks_per_slice(t()) :: pos_integer()
  def ticks_per_slice(%__MODULE__{} = sim), do: call_returning!(sim, "sim_ticks_per_slice", [])

  @doc """
  Largest view delta of a frame that walks or jumps outside a burst, in hundredths of a degree.

  `burst/4` tells the one of a certain frame.
  """
  @spec turn_cap(t()) :: non_neg_integer()
  def turn_cap(%__MODULE__{} = sim), do: call_returning!(sim, "sim_turn_cap", [])

  @doc "Ticks that an overwatch zone of `radius` metres takes from the frames of its plan."
  @spec zone_reserved_ticks(t(), radius :: float()) :: {:ok, non_neg_integer()} | {:error, error()}
  def zone_reserved_ticks(%__MODULE__{} = sim, radius) when is_float(radius) do
    with :ok <- to_result(call_returning!(sim, "sim_zone_reserved_ticks", [radius])) do
      <<ticks::little-32>> = read_output(sim)
      {:ok, ticks}
    end
  end

  @doc "Ticks that throwing a grenade takes from the frames of its plan."
  @spec grenade_reserved_ticks(t()) :: non_neg_integer()
  def grenade_reserved_ticks(%__MODULE__{} = sim) do
    call_returning!(sim, "sim_grenade_reserved_ticks", [])
  end

  @doc "The state at match start, with each player standing at the spawn of the same index."
  @spec initial_state(t(), player_count :: pos_integer(), seed()) ::
          {:ok, binary()} | {:error, error()}
  def initial_state(%__MODULE__{} = sim, player_count, seed)
      when is_integer(player_count) and seed in 0..0xFFFF_FFFF_FFFF_FFFF do
    # Wasmex takes 64-bit parameters as signed integers.
    <<signed_seed::signed-64>> = <<seed::64>>

    with :ok <- to_result(call_returning!(sim, "sim_initial_state", [player_count, signed_seed])) do
      {:ok, read_output(sim)}
    end
  end

  @doc "The encoded plan of a player who does nothing for the whole slice."
  @spec empty_plan() :: binary()
  def empty_plan, do: <<0::little-16, 0>>

  @doc """
  Checks one player's encoded plan for the slice that starts from `state`.

  `player` is the player's index. The state matters because banked time allows faster turns.
  """
  @spec validate_plan(t(), state :: binary(), player :: non_neg_integer(), plan :: binary()) ::
          :ok | {:error, error()}
  def validate_plan(%__MODULE__{} = sim, state, player, plan)
      when is_binary(state) and is_integer(player) and is_binary(plan) do
    call_with_inputs(sim, "sim_validate_plan", [state, player, plan])
  end

  @doc """
  What an encoded plan so far makes of the time that a player has banked.

  `player` is the player's index. An empty plan asks about `state` itself.
  """
  @spec burst(t(), state :: binary(), player :: non_neg_integer(), plan :: binary()) ::
          {:ok, burst()} | {:error, error()}
  def burst(%__MODULE__{} = sim, state, player, plan) when is_binary(state) and is_integer(player) and is_binary(plan) do
    with :ok <- call_with_inputs(sim, "sim_burst", [state, player, plan]) do
      <<left::little-32, turn_cap::little-32, standing_turn_cap::little-32, banks::little-32>> =
        read_output(sim)

      standing_turn_cap = if standing_turn_cap == @no_cap, do: :infinity, else: standing_turn_cap
      {:ok, %{left: left, turn_cap: turn_cap, standing_turn_cap: standing_turn_cap, banks: banks}}
    end
  end

  @doc "Plays one slice from `state`. `plans` holds one encoded plan per player, in player order."
  @spec resolve(t(), state :: binary(), plans :: [binary()]) ::
          {:ok, resolved()} | {:error, error()}
  def resolve(%__MODULE__{} = sim, state, plans) when is_binary(state) and is_list(plans) do
    with :ok <- call_with_inputs(sim, "sim_resolve", [state, IO.iodata_to_binary(plans)]) do
      <<hash::little-64, state_len::little-32, state::binary-size(state_len), trace::binary>> =
        read_output(sim)

      {:ok, %{state: state, trace: trace, hash: Base.encode16(<<hash::64>>, case: :lower)}}
    end
  end

  @doc """
  The point of the level under a player's crosshair, or `nil` if there is none.

  `player` is the player's index. The view is first turned by the given hundredths of a degree, as
  a frame of a plan would turn it.
  """
  @spec aim(
          t(),
          state :: binary(),
          player :: non_neg_integer(),
          yaw_delta :: integer(),
          pitch_delta :: integer()
        ) :: {:ok, point() | nil} | {:error, error()}
  def aim(%__MODULE__{} = sim, state, player, yaw_delta \\ 0, pitch_delta \\ 0)
      when is_binary(state) and is_integer(player) and is_integer(yaw_delta) and is_integer(pitch_delta) do
    with :ok <- call_with_inputs(sim, "sim_aim", [state, player, yaw_delta, pitch_delta]) do
      case read_output(sim) do
        <<x::little-float-32, y::little-float-32, z::little-float-32>> -> {:ok, {x, y, z}}
        <<>> -> {:ok, nil}
      end
    end
  end

  @doc """
  Where the grenade that an encoded plan throws would be after each tick.

  `player` is the player's index. The plan can be one in progress: only what it does up to the
  throw counts. The first place is one tick after the throw, the last is that of the blast. There
  are none if the plan has no throw. It does not matter whether the player has a grenade.
  """
  @spec grenade_path(t(), state :: binary(), player :: non_neg_integer(), plan :: binary()) ::
          {:ok, [point()]} | {:error, error()}
  def grenade_path(%__MODULE__{} = sim, state, player, plan)
      when is_binary(state) and is_integer(player) and is_binary(plan) do
    with :ok <- call_with_inputs(sim, "sim_grenade_path", [state, player, plan]) do
      <<_count::little-32, positions::binary>> = read_output(sim)

      path =
        for <<x::little-float-32, y::little-float-32, z::little-float-32 <- positions>>,
          do: {x, y, z}

      {:ok, path}
    end
  end

  @doc "Every style that a bot can have."
  @spec bot_styles() :: [bot_style()]
  def bot_styles, do: @bot_styles

  @doc """
  The encoded plan of a bot that plays the player at index `player`, for the slice that starts from
  `state`, and the bot's new memory.

  Pass that memory in with the next state of the same match. The plan is always valid. The same
  arguments always give the same result.
  """
  @spec bot_plan(t(), state :: binary(), player :: non_neg_integer(), bot_style(), bot_memory()) ::
          {:ok, %{plan: binary(), memory: bot_memory()}} | {:error, error()}
  def bot_plan(%__MODULE__{} = sim, state, player, style, memory)
      when is_binary(state) and is_integer(player) and style in @bot_styles and is_binary(memory) do
    number = Enum.find_index(@bot_styles, &(&1 == style))

    with :ok <- call_with_inputs(sim, "sim_bot_plan", [state, player, number, memory]) do
      <<plan_len::little-32, plan::binary-size(plan_len), memory::binary>> = read_output(sim)
      {:ok, %{plan: plan, memory: memory}}
    end
  end

  @doc """
  Advances one player by exactly the frames in its encoded plan, without ending the slice.

  `player` is the player's index. Everyone else stays as they are and blocks the way, and nobody
  fires. Previewing two plans in turn equals previewing their concatenation, if both name the same
  zone. Only the length of each plan is limited, not the total.
  """
  @spec preview(t(), state :: binary(), player :: non_neg_integer(), plan :: binary()) ::
          {:ok, previewed()} | {:error, error()}
  def preview(%__MODULE__{} = sim, state, player, plan)
      when is_binary(state) and is_integer(player) and is_binary(plan) do
    with :ok <- call_with_inputs(sim, "sim_preview", [state, player, plan]) do
      <<state_len::little-32, state::binary-size(state_len), zone_live, trace::binary>> =
        read_output(sim)

      {:ok, %{state: state, trace: trace, zone_live: zone_live == 1}}
    end
  end

  @doc "The scoreboard of `state`, in player order."
  @spec scores(t(), state :: binary()) :: {:ok, [score()]} | {:error, error()}
  def scores(%__MODULE__{} = sim, state) when is_binary(state) do
    with :ok <- call_with_inputs(sim, "sim_scores", [state]) do
      scores =
        for <<frags::little-signed-32, health::little-32, alive <- read_output(sim)>> do
          %{frags: frags, health: health, alive: alive == 1}
        end

      {:ok, scores}
    end
  end

  # Calls a function returning a status code. It takes a pointer and length per binary input;
  # numbers are passed as they are.
  defp call_with_inputs(sim, name, inputs) do
    params = Enum.map(inputs, &to_params(sim, &1))
    status = call_returning!(sim, name, Enum.concat(params))
    for [_ptr, _len] = buffer <- params, do: call!(sim, "sim_free", buffer)
    to_result(status)
  end

  defp to_params(_sim, input) when is_number(input), do: [input]

  defp to_params(sim, input) when is_binary(input) do
    len = byte_size(input)
    ptr = call_returning!(sim, "sim_alloc", [len])
    :ok = Memory.write_binary(sim.store, sim.memory, ptr, input)
    [ptr, len]
  end

  defp read_output(sim) do
    ptr = call_returning!(sim, "sim_out_ptr", [])
    len = call_returning!(sim, "sim_out_len", [])
    Memory.read_binary(sim.store, sim.memory, ptr, len)
  end

  defp call_returning!(sim, name, params) do
    [result] = call!(sim, name, params)
    result
  end

  defp call!(sim, name, params) do
    {:ok, results} = Wasmex.call_function(sim.pid, name, params)
    results
  end

  # An unknown code means this module and the compiled one disagree, so it raises.
  defp to_result(0), do: :ok
  defp to_result(code), do: {:error, Map.fetch!(@errors, code)}
end
