defmodule FpsGame.Rooms.Player do
  @moduledoc false

  alias FpsGame.Sim

  @max_name_length 20
  @token_bytes 16

  @enforce_keys [:name]
  defstruct [:name, :token, :bot, :pid, :monitor, :plan, ready: false]

  # `bot` is nil for a human. A bot has no token, process or plan of its own, and is always ready.
  # `pid` and `monitor` are nil while a human is disconnected. `plan` is the latest valid draft for
  # the current slice.
  @type t :: %__MODULE__{
          name: String.t(),
          token: String.t() | nil,
          bot: Sim.bot_style() | nil,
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

  @spec new_bot(style :: String.t(), taken_names :: [String.t()]) ::
          {:ok, t()} | {:error, :bad_style}
  def new_bot(style, taken_names) when is_binary(style) and is_list(taken_names) do
    case Enum.find(Sim.bot_styles(), &(Atom.to_string(&1) == style)) do
      nil ->
        {:error, :bad_style}

      bot ->
        name = unique_name("Bot " <> String.capitalize(style), taken_names)
        {:ok, %__MODULE__{name: name, bot: bot, ready: true}}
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
  def reset(%__MODULE__{} = player), do: %{player | ready: player.bot != nil, plan: nil}

  @doc "Whether the player takes part right now, which a bot always does."
  @spec connected?(t()) :: boolean()
  def connected?(%__MODULE__{} = player), do: player.bot != nil or present?(player)

  @doc "Whether the player is a human with a connection."
  @spec present?(t()) :: boolean()
  def present?(%__MODULE__{} = player), do: player.pid != nil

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
