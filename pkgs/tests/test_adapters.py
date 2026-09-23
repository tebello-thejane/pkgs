#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest"]
# ///
"""Every adapter's pure parse() against verbatim captures from this box."""
import json
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import pytest  # noqa: E402
from _load import FIXTURES, fixture, pkgs  # noqa: E402


def ctx(**kw):
    return pkgs.Context(config=pkgs.Config(), **kw)


def by_name(packages):
    return {p.name: p for p in packages}


class TestApt:
    def raw(self):
        return {
            "manual": fixture("apt", "manual.txt").split(),
            "status": fixture("apt", "status.tsv"),
            "lists": json.loads(fixture("apt", "lists.json")),
        }

    def test_requested_only_by_default(self):
        pk = by_name(pkgs.AptAdapter(ctx()).parse(self.raw()))
        assert set(pk) == set(self.raw()["manual"])
        assert all(p.requested for p in pk.values())

    def test_all_apt_includes_dependencies_but_not_removed(self):
        pk = by_name(pkgs.AptAdapter(ctx(all_apt=True)).parse(self.raw()))
        assert "accountsservice" not in pk  # status config-files
        assert "libc6" in pk

    def test_curl_bins_path_and_time(self):
        pk = by_name(pkgs.AptAdapter(ctx(all_apt=True)).parse(self.raw()))
        curl = pk["curl"]
        assert curl.bins == ["curl"] and curl.path == "/usr/bin/curl"
        assert curl.installed_at_basis == "mtime:/var/lib/dpkg/info/curl.list"
        assert curl.installed_at is not None
        assert curl.scope == "system" and curl.source == "apt"
        assert curl.commands == {
            "remove": "sudo apt remove curl",
            "upgrade": "sudo apt install --only-upgrade curl",
            "info": "apt show curl",
        }
        assert curl.extra == {"arch": "amd64"}

    def test_apt_multiarch_list_name(self):
        pk = by_name(pkgs.AptAdapter(ctx(all_apt=True)).parse(self.raw()))
        assert pk["libc6"].installed_at_basis == "mtime:/var/lib/dpkg/info/libc6:amd64.list"

    def test_missing_list_file_degrades(self):
        raw = self.raw()
        raw["lists"]["curl"] = None
        pk = by_name(pkgs.AptAdapter(ctx(all_apt=True)).parse(raw))
        assert pk["curl"].installed_at is None and pk["curl"].installed_at_basis == "unknown"
        assert pk["curl"].bins == [] and pk["curl"].path is None

    def test_empty_and_malformed(self):
        assert pkgs.AptAdapter(ctx()).parse({"manual": [], "status": "", "lists": {}}) == []
        with pytest.raises(pkgs.AdapterError):
            pkgs.AptAdapter(ctx()).parse({"manual": [], "status": "no tabs here\n", "lists": {}})


class TestSnap:
    def raw(self):
        return {
            "list": fixture("snap", "list.txt"),
            "current_mtimes": json.loads(fixture("snap", "current_mtimes.json")),
            "snap_bin": fixture("snap", "snap_bin.txt").split(),
        }

    def test_snap_header_driven_columns(self):
        header = "Name   Version      Rev  Tracking  Publisher    Notes"
        line   = "foo    1.0 beta 2   12   latest    Some Corp**  -"
        cols = pkgs.fixed_columns(header)
        row = pkgs.split_fixed(line, cols)
        assert row == {"Name": "foo", "Version": "1.0 beta 2", "Rev": "12", "Tracking": "latest",
                       "Publisher": "Some Corp**", "Notes": "-"}

    def _pick(self, name):
        pk = by_name(pkgs.SnapAdapter(ctx()).parse(self.raw()))
        if name not in pk:
            pytest.skip(f"snap `{name}` not installed on this box; fixture does not cover it")
        return pk[name]

    def test_btop(self):
        btop = self._pick("btop")
        assert btop.version and btop.origin == "latest/stable"
        assert btop.bins == ["btop"] and btop.path == "/snap/bin/btop"
        assert btop.requested is True and btop.scope == "system"
        assert btop.installed_at_basis == "mtime:/snap/btop/current"
        assert btop.extra["publisher"] == "kz6fittycent" and btop.extra["notes"] == "-"
        assert btop.commands["remove"] == "sudo snap remove btop"
        assert btop.commands["upgrade"] == "sudo snap refresh btop"
        assert btop.commands["info"] == "snap info btop"

    def test_bases_and_themes_not_requested(self):
        pk = by_name(pkgs.SnapAdapter(ctx()).parse(self.raw()))
        for n in ("bare", "core", "core22", "snapd", "gtk-common-themes"):
            if n in pk:
                assert pk[n].requested is False, n
        assert pk["btop"].requested is True

    def test_duplicate_rows_collapse(self):
        rows = pkgs.SnapAdapter(ctx()).parse(self.raw())
        keys = [p.key() for p in rows]
        assert len(keys) == len(set(keys))

    def test_empty_and_malformed(self):
        assert pkgs.SnapAdapter(ctx()).parse({"list": "", "current_mtimes": {}, "snap_bin": []}) == []
        assert pkgs.SnapAdapter(ctx()).parse({"list": "No snaps are installed yet.\n", "current_mtimes": {}, "snap_bin": []}) == []
        with pytest.raises(pkgs.AdapterError):
            pkgs.SnapAdapter(ctx()).parse({"list": "Garbage Header\nx y\n", "current_mtimes": {}, "snap_bin": []})


class TestFlatpak:
    def raw(self):
        return {
            "list": fixture("flatpak", "list.tsv"),
            "apps": fixture("flatpak", "apps.txt").split(),
            "current_mtimes": json.loads(fixture("flatpak", "current_mtimes.json")),
            "exports": ["com.vscodium.codium"],
            "system_writable": False,
        }

    def _pick(self, name):
        pk = by_name(pkgs.FlatpakAdapter(ctx()).parse(self.raw()))
        if name not in pk:
            pytest.skip(f"flatpak `{name}` not installed on this box")
        return pk[name]

    def test_codium(self):
        c = self._pick("com.vscodium.codium")
        assert c.requested is True and c.bins == ["com.vscodium.codium"]
        assert c.version and c.origin == "flathub" and c.scope == "system"
        assert c.path == "/var/lib/flatpak/exports/bin/com.vscodium.codium"
        assert c.commands["remove"] == "sudo flatpak uninstall com.vscodium.codium"
        assert c.commands["info"] == "flatpak info com.vscodium.codium"
        assert c.extra["ref"].startswith("com.vscodium.codium/") and c.extra["installation"] == "system"

    def test_runtimes_not_requested_and_deduped(self):
        rows = pkgs.FlatpakAdapter(ctx()).parse(self.raw())
        keys = [p.key() for p in rows]
        assert len(keys) == len(set(keys))
        gl = by_name(rows)["org.freedesktop.Platform.GL.default"]
        assert gl.requested is False and gl.bins == []

    def test_empty_version_becomes_null(self):
        pk = by_name(pkgs.FlatpakAdapter(ctx()).parse(self.raw()))
        assert pk["org.freedesktop.Platform.GL.Debug.default"].version is None

    def test_user_scope_and_no_sudo(self):
        raw = self.raw()
        raw["list"] = "org.example.App\t1.0\tflathub\tuser\torg.example.App/x86_64/stable\n"
        raw["apps"] = ["org.example.App"]
        pk = by_name(pkgs.FlatpakAdapter(ctx()).parse(raw))
        assert pk["org.example.App"].scope == "user"
        assert pk["org.example.App"].commands["remove"] == "flatpak uninstall org.example.App"

    def test_empty_and_malformed(self):
        assert pkgs.FlatpakAdapter(ctx()).parse({**self.raw(), "list": ""}) == []
        with pytest.raises(pkgs.AdapterError):
            pkgs.FlatpakAdapter(ctx()).parse({**self.raw(), "list": "only\ttwo\n"})


class TestBrew:
    PREFIX = "/home/linuxbrew/.linuxbrew"

    def raw(self):
        return {"info": fixture("brew", "info.json"), "prefix": self.PREFIX,
                "bin_links": json.loads(fixture("brew", "bin_links.json"))}

    def _pick(self, name):
        pk = by_name(pkgs.BrewAdapter(ctx()).parse(self.raw()))
        if name not in pk:
            pytest.skip(f"brew `{name}` not installed on this box")
        return pk[name]

    def test_fzf(self):
        fzf = self._pick("fzf")
        assert fzf.version and fzf.origin == "homebrew/core"
        assert "fzf" in fzf.bins
        assert fzf.path == f"{self.PREFIX}/bin/fzf"
        assert fzf.installed_at_basis == "manager"
        # installed_at_time is the `time` field on the capture's installed[0]
        info = json.loads(fixture("brew", "info.json"))
        epoch = next(f for f in info["formulae"] if f["name"] == "fzf")["installed"][0]["time"]
        assert fzf.installed_at == pkgs.iso_from_epoch(epoch)
        assert fzf.extra["tap"] == "homebrew/core" and fzf.extra["linked"] is True
        assert fzf.commands == {"remove": "brew uninstall fzf", "upgrade": "brew upgrade fzf", "info": "brew info fzf"}

    def test_ncurses_has_many_bins(self):
        nc = self._pick("ncurses")
        assert "clear" in nc.bins and "captoinfo" in nc.bins

    def test_empty_and_malformed(self):
        assert pkgs.BrewAdapter(ctx()).parse({"info": '{"formulae":[],"casks":[]}', "prefix": self.PREFIX, "bin_links": {}}) == []
        with pytest.raises(pkgs.AdapterError):
            pkgs.BrewAdapter(ctx()).parse({"info": "not json", "prefix": self.PREFIX, "bin_links": {}})


class TestCargo:
    def raw(self):
        return {"crates2": fixture("cargo", "crates2.json"), "cargo_home": "/home/wsl/.cargo",
                "bin_mtimes": json.loads(fixture("cargo", "bin_mtimes.json"))}

    def _pick(self, name):
        pk = by_name(pkgs.CargoAdapter(ctx()).parse(self.raw()))
        if name not in pk:
            pytest.skip(f"cargo crate `{name}` not installed on this box")
        return pk[name]

    def test_ekphos_from_crates_io(self):
        e = self._pick("ekphos")
        assert e.version == "0.50.20" and e.origin == "crates.io"
        assert "ekphos" in e.bins and e.path == "/home/wsl/.cargo/bin/ekphos"
        assert e.installed_at_basis == "mtime:/home/wsl/.cargo/bin/ekphos"
        assert e.commands == {"remove": "cargo uninstall ekphos", "upgrade": "cargo install ekphos", "info": "cargo info ekphos"}
        assert e.extra["profile"] == "release"
        assert e.extra["target"].startswith("x86_64-")

    def test_path_install(self):
        a = self._pick("agentwatch-tui")
        assert a.origin == "path+file:///home/wsl/agentwatch" and "agentwatch" in a.bins
        assert a.commands["upgrade"] == "cargo install --path /home/wsl/agentwatch"
        assert "info" not in a.commands

    def test_git_install_synthetic(self):
        raw = self.raw()
        raw["crates2"] = json.dumps({"installs": {
            "foo 0.1.0 (git+https://github.com/x/foo#abc123)": {
                "version_req": None, "bins": ["foo"], "features": ["a"], "all_features": False,
                "no_default_features": False, "profile": "release", "target": "t", "rustc": "r"}}})
        pk = by_name(pkgs.CargoAdapter(ctx()).parse(raw))
        assert pk["foo"].commands["upgrade"] == "cargo install --git https://github.com/x/foo foo"
        assert pk["foo"].extra["features"] == ["a"]

    def test_empty_and_malformed(self):
        assert pkgs.CargoAdapter(ctx()).parse({**self.raw(), "crates2": '{"installs":{}}'}) == []
        with pytest.raises(pkgs.AdapterError):
            pkgs.CargoAdapter(ctx()).parse({**self.raw(), "crates2": '{"installs":{"bad key":{}}}'})


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v"]))
