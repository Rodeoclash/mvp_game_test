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

  defp build_text(build) do
    if build, do: String.slice(build, 0, 7), else: "unknown"
  end

  # `running` is the build of this server.
  defp build_note(build, running) do
    case build do
      ^running -> nil
      nil -> "older build, which it does not name"
      _other -> "older build, replay with that commit"
    end
  end
end
