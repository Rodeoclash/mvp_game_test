defmodule FpsGameWeb.DemoHTML do
  @moduledoc """
  Pages rendered by DemoController.
  """
  use FpsGameWeb, :html

  embed_templates "demo_html/*"

  defp player_text(player) do
    kind = if player.style, do: "Bot #{String.capitalize(player.style)}", else: "Human"
    "#{kind} #{player.frags}"
  end
end
