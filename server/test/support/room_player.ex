defmodule FpsGame.RoomPlayer do
  @moduledoc """
  A player of a room, with a process of its own that stands in for its connection.

  The process hands every message of the room to the test as `{pid, message}`.
  """

  alias FpsGame.Rooms

  @enforce_keys [:room_id, :pid, :token, :slot, :snapshot]
  defstruct @enforce_keys

  @doc "Joins a room, or returns to it with a token."
  def join!(room_id, name, token \\ nil) do
    pid = start_connection()
    {:ok, joined} = Rooms.join(room_id, name, token, pid)
    struct!(__MODULE__, Map.merge(joined, %{room_id: room_id, pid: pid}))
  end

  def rejoin!(player), do: join!(player.room_id, "ignored", player.token)

  @doc "Ends the player's process and waits until it is gone."
  def hang_up(player) do
    monitor = Process.monitor(player.pid)
    send(player.pid, :hang_up)

    receive do
      {:DOWN, ^monitor, :process, _pid, _reason} -> :ok
    end
  end

  def set_ready(player, ready? \\ true), do: Rooms.set_ready(player.room_id, player.token, ready?)

  def put_plan(player, plan), do: Rooms.put_plan(player.room_id, player.token, plan)

  def add_bot(player, style), do: Rooms.add_bot(player.room_id, player.token, style)

  def remove_bot(player, index), do: Rooms.remove_bot(player.room_id, player.token, index)

  def set_map(player, map), do: Rooms.set_map(player.room_id, player.token, map)

  def leave(player), do: Rooms.leave(player.room_id, player.token)

  defp start_connection do
    test = self()
    spawn_link(fn -> forward(test) end)
  end

  defp forward(test) do
    receive do
      :hang_up ->
        :ok

      message ->
        send(test, {self(), message})
        forward(test)
    end
  end
end
