defmodule FpsGameWeb.Layouts do
  @moduledoc """
  What the pages are rendered in.
  """
  use FpsGameWeb, :html

  embed_templates "layouts/*"

  @doc "The frame of a page of text. The pages with a game do without it."
  slot :inner_block, required: true

  def app(assigns) do
    ~H"""
    <main>
      {render_slot(@inner_block)}
    </main>
    """
  end
end
