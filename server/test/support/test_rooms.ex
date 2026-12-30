defmodule FpsGameWeb.TestRooms do
  @moduledoc """
  Rooms that close when the test ends.
  """

  alias FpsGame.Rooms
  alias FpsGame.Rooms.Room

  @doc "Opens a room whose phases only end once every player is ready. Playback takes 1 ms."
  def create_room(opts \\ []) do
    opts = Keyword.merge([planning_seconds: 60, match_seconds: 600, playback_speed: 1500], opts)
    {:ok, room_id} = Rooms.create(opts)
    close_room_on_exit(room_id)
    room_id
  end

  def close_room_on_exit(room_id), do: ExUnit.Callbacks.on_exit(fn -> close_room(room_id) end)

  def close_room(room_id) do
    if pid = Room.whereis(room_id) do
      DynamicSupervisor.terminate_child(FpsGame.Rooms.DynamicSupervisor, pid)
    end
  end
end
