defmodule FpsGameWeb.HealthControllerTest do
  use FpsGameWeb.ConnCase, async: true

  test "GET /health/live", %{conn: conn} do
    conn = get(conn, ~p"/health/live")
    assert response(conn, 200) == "ok"
  end
end
