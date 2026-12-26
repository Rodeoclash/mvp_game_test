defmodule FpsGameWeb.SandboxHTML do
  @moduledoc """
  Pages rendered by SandboxController.
  """
  use FpsGameWeb, :html

  import FpsGameWeb.GameComponents

  embed_templates "sandbox_html/*"
end
