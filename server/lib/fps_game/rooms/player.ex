defmodule FpsGame.Rooms.Player do
  @moduledoc false

  @max_name_length 20
  @token_bytes 16

  @enforce_keys [:token, :name]
  defstruct [:token, :name, :pid, :monitor, :plan, ready: false]

  # `pid` and `monitor` are nil while the player is disconnected. `plan` is the latest valid draft
  # for the current slice.
  @type t :: %__MODULE__{
          token: String.t(),
          name: String.t(),
          pid: pid() | nil,
          monitor: reference() | nil,
          plan: binary() | nil,
          ready: boolean()
        }

  @spec new(name :: String.t(), taken_names :: [String.t()]) :: {:ok, t()} | {:error, :bad_name}
  def new(name, taken_names) when is_binary(name) and is_list(taken_names) do
    # Also refuses bytes that are not UTF-8, which the other functions of String do not expect.
    name = if String.printable?(name), do: String.trim(name), else: ""

    if String.length(name) in 1..@max_name_length do
      token = Base.url_encode64(:crypto.strong_rand_bytes(@token_bytes), padding: false)
      {:ok, %__MODULE__{token: token, name: unique_name(name, taken_names)}}
    else
      {:error, :bad_name}
    end
  end

  @doc "Ties the player to a process, in place of the one it had."
  @spec connect(t(), pid()) :: t()
  def connect(%__MODULE__{} = player, pid) when is_pid(pid) do
    %{disconnect(player) | pid: pid, monitor: Process.monitor(pid)}
  end

  @spec disconnect(t()) :: t()
  def disconnect(%__MODULE__{} = player) do
    if player.monitor, do: Process.demonitor(player.monitor, [:flush])
    reset(%{player | pid: nil, monitor: nil})
  end

  @doc "Forgets what the player did in the phase that ended."
  @spec reset(t()) :: t()
  def reset(%__MODULE__{} = player), do: %{player | ready: false, plan: nil}

  @spec connected?(t()) :: boolean()
  def connected?(%__MODULE__{} = player), do: player.pid != nil

  defp unique_name(name, taken_names) do
    2
    |> Stream.iterate(&(&1 + 1))
    |> Stream.map(&numbered_name(name, &1))
    |> then(&Stream.concat([name], &1))
    |> Enum.find(&(&1 not in taken_names))
  end

  defp numbered_name(name, number) do
    suffix = " #{number}"
    String.slice(name, 0, @max_name_length - String.length(suffix)) <> suffix
  end
end
