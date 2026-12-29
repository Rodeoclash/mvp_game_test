defmodule FpsGameWeb.RoomChannel do
  @moduledoc """
  A player's connection to a room, on the topic `room:<room id>`.

  ## Joining

  The parameters are `{"name": string, "token": string | null}`. The reply is
  `{"token": string, "slot": integer}`, or an error with the `reason` `not_found`, `in_progress`,
  `full` or `bad_name`.

  The reply always arrives before the first event. A client that joins again with its token
  returns to its slot and is told everything about the room as it is now. If two connections use the
  same token, only the latest one gets events.

  ## Events from the server

  `lobby`, `started`, `slice`, `status` and `finished`, with the payloads described in
  `FpsGameWeb.RoomJSON`.

  ## Events from the client

    * `ready`, `{"ready": boolean}`
    * `plan`, `{"plan": string}`, an encoded plan in Base64
    * `add_bot`, `{"style": string}`, which adds a bot to the lobby. The style is `camper`, `rusher`,
      `strafer`, `peeker`, `sieger`, `adaptive` or `human`. Its errors are `in_progress`, `full` and
      `bad_style`
    * `remove_bot`, `{"index": integer}`, the bot's position in the lobby's `players`. Its errors are
      `in_progress` and `not_a_bot`
    * `set_map`, `{"map": string}`, one of the lobby's `maps`, for the next match. Its errors are
      `in_progress` and `bad_map`
    * `leave`, which disconnects the player and closes the channel

  Each is answered with `ok`, or with an error whose `reason` is the name of an error of
  `FpsGame.Rooms`.
  """
  use FpsGameWeb, :channel

  alias FpsGame.Rooms
  alias FpsGameWeb.RoomJSON

  require Logger

  # The room sends its first messages while this runs. They wait in the mailbox until the reply is
  # on its way.
  @impl true
  def join("room:" <> room_id, params, socket) do
    case Rooms.join(room_id, Map.get(params, "name", ""), params["token"], self()) do
      {:ok, %{token: token, slot: slot}} ->
        {:ok, %{token: token, slot: slot}, assign(socket, room_id: room_id, token: token)}

      {:error, error} ->
        {:error, %{reason: error}}
    end
  end

  @impl true
  def handle_in("ready", params, socket) do
    %{"ready" => ready?} = params
    {:reply, to_reply(Rooms.set_ready(socket.assigns.room_id, socket.assigns.token, ready?)), socket}
  end

  def handle_in("plan", params, socket) do
    %{"plan" => encoded} = params

    result =
      case Base.decode64(encoded) do
        {:ok, plan} -> Rooms.put_plan(socket.assigns.room_id, socket.assigns.token, plan)
        :error -> {:error, :bad_plan_encoding}
      end

    {:reply, to_reply(result), socket}
  end

  def handle_in("add_bot", params, socket) do
    %{"style" => style} = params
    {:reply, to_reply(Rooms.add_bot(socket.assigns.room_id, socket.assigns.token, style)), socket}
  end

  def handle_in("remove_bot", params, socket) do
    %{"index" => index} = params
    {:reply, to_reply(Rooms.remove_bot(socket.assigns.room_id, socket.assigns.token, index)), socket}
  end

  def handle_in("set_map", params, socket) do
    %{"map" => map} = params
    {:reply, to_reply(Rooms.set_map(socket.assigns.room_id, socket.assigns.token, map)), socket}
  end

  def handle_in("leave", _params, socket) do
    :ok = Rooms.leave(socket.assigns.room_id, socket.assigns.token)
    {:stop, :normal, :ok, socket}
  end

  @impl true
  def handle_info({:room, event, payload}, socket) do
    push(socket, Atom.to_string(event), RoomJSON.event(event, payload))
    {:noreply, socket}
  end

  def handle_info(message, socket) do
    Logger.warning("Room channel received an unexpected message: #{inspect(message)}")
    {:noreply, socket}
  end

  defp to_reply(:ok), do: :ok
  defp to_reply({:error, error}), do: {:error, %{reason: error}}
end
