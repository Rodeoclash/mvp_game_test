defmodule FpsGame.DemosTest do
  use ExUnit.Case, async: true

  alias FpsGame.Demos

  @moduletag :tmp_dir

  describe "record/2" do
    test "writes all it takes to resolve the match again", %{tmp_dir: dir} do
      recording = recording()
      assert Demos.record(dir, recording) == :ok
      assert {:ok, path} = Demos.fetch_path(dir, recording.id)
      assert Path.basename(path) == recording.id <> ".json"
      {ended_at, demo} = path |> File.read!() |> JSON.decode!() |> Map.pop!("ended_at")

      assert {:ok, ended_at, 0} = DateTime.from_iso8601(ended_at)
      assert DateTime.diff(DateTime.utc_now(), ended_at) in 0..60

      assert demo == %{
               "version" => 2,
               "build" => recording.build,
               "abi_version" => 18,
               "state_version" => 11,
               "id" => recording.id,
               "map" => "office01",
               "config" => %{"move_speed" => 10.5, "tick_rate" => 60},
               "seed" => "18446744073709551615",
               "players" => [
                 %{"slot" => 0, "kind" => "human", "style" => nil},
                 %{"slot" => 1, "kind" => "bot", "style" => "adaptive"}
               ],
               "slices" => [%{"plans" => ["00000000000000", "00000000000000"], "hash" => "00000000000000ff"}]
             }
    end

    test "creates the directory", %{tmp_dir: dir} do
      dir = Path.join(dir, "new/demos")
      assert Demos.record(dir, recording()) == :ok
      assert [_demo] = Demos.list(dir)
    end

    test "says why it could not write", %{tmp_dir: dir} do
      file = Path.join(dir, "file")
      File.write!(file, "")
      assert {:error, reason} = Demos.record(file, recording())
      assert is_atom(reason)
    end
  end

  describe "list/1" do
    test "has the latest first", %{tmp_dir: dir} do
      recordings = for _ <- 1..3, do: recording()
      for recording <- recordings, do: :ok = Demos.record(dir, recording)
      demos = Demos.list(dir)

      assert Enum.map(demos, & &1.id) == recordings |> Enum.map(& &1.id) |> Enum.reverse()

      assert [%{map: "office01", build: "0123456789abcdef0123456789abcdef01234567", slice_count: 1, players: players} | _] =
               demos

      assert players == [%{style: nil, frags: 2}, %{style: "adaptive", frags: -1}]
    end

    test "has demos from before they named their build", %{tmp_dir: dir} do
      recording = recording()
      :ok = Demos.record(dir, recording)
      path = Path.join(dir, recording.id <> ".summary")
      old = path |> File.read!() |> JSON.decode!() |> Map.delete("build")
      File.write!(path, JSON.encode!(old))

      assert [%{build: nil, map: "office01"}] = Demos.list(dir)
    end

    test "is empty without a directory", %{tmp_dir: dir} do
      assert Demos.list(Path.join(dir, "missing")) == []
    end
  end

  test "fetch_path/2 finds nothing but demos", %{tmp_dir: dir} do
    demos = Path.join(dir, "demos")
    recording = recording()
    :ok = Demos.record(demos, recording)
    File.write!(Path.join(dir, "secret.json"), "{}")
    File.write!(Path.join(demos, "other.json"), "{}")

    for id <- [
          "",
          "other",
          "../secret",
          "../demos/#{recording.id}",
          recording.id <> "\n",
          recording.id <> "0",
          recording.id <> ".json",
          recording.id <> "/../" <> recording.id,
          recording.id <> <<0>>,
          <<255>>,
          String.upcase(recording.id)
        ] do
      assert {id, Demos.fetch_path(demos, id)} == {id, {:error, :not_found}}
    end
  end

  defp recording do
    %{
      id: unique_id(),
      build: "0123456789abcdef0123456789abcdef01234567",
      abi_version: 18,
      state_version: 11,
      map: "office01",
      config_json: ~s({"move_speed": 10.5, "tick_rate": 60}),
      seed: 0xFFFF_FFFF_FFFF_FFFF,
      players: [%{style: nil, frags: 2}, %{style: :adaptive, frags: -1}],
      slices: [%{plans: ["00000000000000", "00000000000000"], hash: "00000000000000ff"}]
    }
  end

  # With a letter in it, so that it differs in upper case.
  defp unique_id do
    number = [:positive] |> System.unique_integer() |> Integer.to_string() |> String.pad_leading(12, "0")
    "abcdef01-0000-4000-8000-#{number}-1"
  end
end
