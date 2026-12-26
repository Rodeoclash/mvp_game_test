defmodule FpsGameWeb.SandboxHTML do
  @moduledoc """
  Pages rendered by SandboxController.
  """
  use FpsGameWeb, :html

  embed_templates "sandbox_html/*"
end
