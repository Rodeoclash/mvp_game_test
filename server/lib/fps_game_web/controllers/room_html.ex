defmodule FpsGameWeb.RoomHTML do
  @moduledoc """
  Pages rendered by RoomController.
  """
  use FpsGameWeb, :html

  import FpsGameWeb.GameComponents

  embed_templates "room_html/*"
end
