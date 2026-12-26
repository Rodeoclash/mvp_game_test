defmodule FpsGameWeb.PageControllerTest do
  use FpsGameWeb.ConnCase, async: true

  test "GET / is served and kept out of search indexes", %{conn: conn} do
    conn = get(conn, ~p"/")
    assert html_response(conn, 200) =~ ~p"/sandbox"
    assert get_resp_header(conn, "x-robots-tag") == ["noindex"]
  end
end
