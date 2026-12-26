defmodule FpsGame.Sim do
  @moduledoc """
  Runs the simulation core.

  States, plans and traces are opaque binaries. Store them and pass them back unchanged.

  A simulation handles one call at a time. Give each process that needs one its own instance.
  """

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
    11 => :bad_player_index
  }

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

  @typedoc "The outcome of one slice. `hash` is the state hash as 16 lowercase hex digits."
  @type resolved :: %{state: binary(), trace: binary(), hash: String.t()}

  @typedoc "The outcome of a preview. `trace` covers only the previewed player."
  @type previewed :: %{state: binary(), trace: binary()}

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
    {:ok, pid} = Wasmex.start_link(%{bytes: File.read!(wasm_path())})
    {:ok, store} = Wasmex.store(pid)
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

  @doc "Ticks in one slice, and so the most frames a plan can have."
  @spec ticks_per_slice(t()) :: pos_integer()
  def ticks_per_slice(%__MODULE__{} = sim), do: call_returning!(sim, "sim_ticks_per_slice", [])

  @doc "Largest view delta per tick, in hundredths of a degree."
  @spec turn_cap(t()) :: non_neg_integer()
  def turn_cap(%__MODULE__{} = sim), do: call_returning!(sim, "sim_turn_cap", [])

  @doc "The state at match start, with each player standing at the spawn of the same index."
  @spec initial_state(t(), player_count :: pos_integer()) :: {:ok, binary()} | {:error, error()}
  def initial_state(%__MODULE__{} = sim, player_count) when is_integer(player_count) do
    with :ok <- to_result(call_returning!(sim, "sim_initial_state", [player_count])) do
      {:ok, read_output(sim)}
    end
  end

  @doc "Checks one player's encoded plan."
  @spec validate_plan(t(), plan :: binary()) :: :ok | {:error, error()}
  def validate_plan(%__MODULE__{} = sim, plan) when is_binary(plan) do
    call_with_inputs(sim, "sim_validate_plan", [plan])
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
  Advances one player by exactly the frames in its encoded plan, without ending the slice.

  `player` is the player's index. Everyone else stays as they are. Previewing two plans in turn
  equals previewing their concatenation. Only the length of each plan is limited, not the total.
  """
  @spec preview(t(), state :: binary(), player :: non_neg_integer(), plan :: binary()) ::
          {:ok, previewed()} | {:error, error()}
  def preview(%__MODULE__{} = sim, state, player, plan)
      when is_binary(state) and is_integer(player) and is_binary(plan) do
    with :ok <- call_with_inputs(sim, "sim_preview", [state, player, plan]) do
      <<state_len::little-32, state::binary-size(state_len), trace::binary>> = read_output(sim)
      {:ok, %{state: state, trace: trace}}
    end
  end

  # Calls a function returning a status code. It takes a pointer and length per binary input;
  # integers are passed as they are.
  defp call_with_inputs(sim, name, inputs) do
    params = Enum.map(inputs, &to_params(sim, &1))
    status = call_returning!(sim, name, Enum.concat(params))
    for [_ptr, _len] = buffer <- params, do: call!(sim, "sim_free", buffer)
    to_result(status)
  end

  defp to_params(_sim, input) when is_integer(input), do: [input]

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
