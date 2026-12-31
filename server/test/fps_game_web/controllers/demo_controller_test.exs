defmodule FpsGameWeb.DemoControllerTest do
  # Changes the configuration.
  use FpsGameWeb.ConnCase, async: false

  alias FpsGame.Demos
  alias FpsGame.Rooms
  alias FpsGameWeb.DemoController
  alias Plug.BasicAuth

  @moduletag :tmp_dir

  @id "00000000-0000-4000-8000-000000000001-2"
  @build "0123456789abcdef0123456789abcdef01234567"

  setup %{tmp_dir: dir} do
    put_config(Rooms, demo_dir: dir, build: @build)

    :ok =
      Demos.record(dir, %{
        id: @id,
        build: @build,
        abi_version: 18,
        state_version: 11,
        map: "office01",
        config_json: "{}",
        seed: 7,
        players: [%{style: nil, frags: 3}, %{style: :rusher, frags: -1}],
        slices: [%{plans: ["00000000000000", "00000000000000"], hash: "0123456789abcdef"}]
      })
  end

  describe "GET /demos" do
    test "lists the demos with a link to each", %{conn: conn} do
      conn = get(conn, ~p"/demos")
      html = conn |> html_response(200) |> LazyHTML.from_document()

      assert get_resp_header(conn, "x-robots-tag") == ["noindex"]
      assert text(html, "demo-map") == "office01"
      assert text(html, "demo-players") == "Human 3, Bot Rusher -1"
      assert text(html, "demo-slices") == "1"

      assert html |> LazyHTML.query("[data-testid=demo-download]") |> LazyHTML.attribute("href") ==
               [~p"/demos/#{@id}"]
    end

    test "tells which build recorded a demo, and whether it is another one", %{conn: conn, tmp_dir: dir} do
      page = fn -> conn |> get(~p"/demos") |> html_response(200) |> LazyHTML.from_document() end

      html = page.()
      assert text(html, "demo-build") == "0123456"
      assert text(html, "demo-build-note") == ""

      put_config(Rooms, build: "another")
      html = page.()
      assert text(html, "demo-build") == "0123456"
      assert text(html, "demo-build-note") == "older build, replay with that commit"

      # As recorded before demos named their build.
      path = Path.join(dir, @id <> ".summary")
      old = path |> File.read!() |> JSON.decode!() |> Map.delete("build")
      File.write!(path, JSON.encode!(old))
      html = page.()
      assert text(html, "demo-build") == "unknown"
      assert text(html, "demo-build-note") == "older build, which it does not name"
    end

    test "says so when there are none", %{conn: conn, tmp_dir: dir} do
      put_config(Rooms, demo_dir: Path.join(dir, "empty"))
      html = conn |> get(~p"/demos") |> html_response(200) |> LazyHTML.from_document()
      assert text(html, "demos-none") =~ "No match"
    end
  end

  describe "GET /demos/:id" do
    test "downloads the file as it is", %{conn: conn, tmp_dir: dir} do
      conn = get(conn, ~p"/demos/#{@id}")
      assert response(conn, 200) == File.read!(Path.join(dir, @id <> ".json"))
      assert %{"id" => @id, "seed" => "7"} = json_response(conn, 200)
      assert get_resp_header(conn, "content-disposition") == [~s(attachment; filename="#{@id}.json")]
      assert get_resp_header(conn, "x-robots-tag") == ["noindex"]
    end

    test "finds no other files", %{conn: conn, tmp_dir: dir} do
      File.write!(Path.join(dir, "other.json"), "{}")

      for id <- ["other", "..%2F#{Path.basename(dir)}%2F#{@id}", "%2Fetc%2Fpasswd", @id <> "0"] do
        assert conn |> get("/demos/" <> id) |> json_response(404)
      end
    end
  end

  test "a password protects both", %{conn: conn} do
    put_config(DemoController, access: {:password, "right"})

    for path <- [~p"/demos", ~p"/demos/#{@id}"] do
      assert conn |> get(path) |> response(401)
      assert conn |> authorize("wrong") |> get(path) |> response(401)
      assert conn |> authorize("right") |> get(path) |> response(200)
    end
  end

  test "neither exists when closed", %{conn: conn} do
    put_config(DemoController, access: :closed)
    for path <- [~p"/demos", ~p"/demos/#{@id}"], do: assert(conn |> get(path) |> response(404))
  end

  defp put_config(module, values) do
    config = Application.fetch_env!(:fps_game, module)
    on_exit(fn -> Application.put_env(:fps_game, module, config) end)
    Application.put_env(:fps_game, module, Keyword.merge(config, values))
  end

  defp authorize(conn, password) do
    put_req_header(conn, "authorization", BasicAuth.encode_basic_auth("anyone", password))
  end

  defp text(html, id) do
    html |> LazyHTML.query("[data-testid=#{id}]") |> LazyHTML.text() |> String.trim()
  end
end
