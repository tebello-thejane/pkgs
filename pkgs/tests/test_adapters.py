#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest"]
# ///
"""Every adapter's pure parse() against verbatim captures from this box."""
import json
import os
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
        assert curl.extra["arch"] == "amd64"
        # exact installed file paths are claim evidence for `loose` (R02)
        assert curl.extra["bin_paths"] == ["/usr/bin/curl"]

    def test_apt_multiarch_list_name(self):
        pk = by_name(pkgs.AptAdapter(ctx(all_apt=True)).parse(self.raw()))
        assert pk["libc6"].installed_at_basis == "mtime:/var/lib/dpkg/info/libc6:amd64.list"
        assert pk["libc6"].ik() == ("apt", "libc6:amd64")

    def test_missing_list_file_degrades(self):
        raw = self.raw()
        raw["lists"]["curl:amd64"] = None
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
            "exports": {"system": ["com.vscodium.codium"], "user": []},
            "system_writable": False,
        }

    def rows(self, raw=None):
        return pkgs.FlatpakAdapter(ctx()).parse(raw or self.raw())

    def _pick(self, name):
        return by_name(self.rows())[name]

    def test_codium(self):
        c = self._pick("com.vscodium.codium")
        assert c.requested is True and c.bins == ["com.vscodium.codium"]
        assert c.version and c.origin == "flathub" and c.scope == "system"
        assert c.path == "/var/lib/flatpak/exports/bin/com.vscodium.codium"
        # commands target this installed instance: installation flag + full ref (R15)
        assert c.commands["remove"] == "sudo flatpak uninstall --system com.vscodium.codium/x86_64/stable"
        assert c.commands["info"] == "flatpak info --system com.vscodium.codium/x86_64/stable"
        assert c.extra["ref"].startswith("com.vscodium.codium/") and c.extra["installation"] == "system"

    def test_every_ref_is_preserved_as_its_own_instance(self):
        # R03 regression: the fixture has 7 refs over 5 (app, installation)
        # pairs; both 23.08-extra branch refs used to be dropped.
        rows = self.rows()
        assert len(rows) == 7
        assert len({p.ik() for p in rows}) == 7
        branches = {p.extra["ref"].rsplit("/", 1)[1]
                    for p in rows if p.name == "org.freedesktop.Platform.GL.default"}
        assert branches == {"23.08", "23.08-extra"}

    def test_runtimes_not_requested(self):
        gl = self._pick("org.freedesktop.Platform.GL.default")
        assert gl.requested is False and gl.bins == []

    def test_empty_version_becomes_null(self):
        assert self._pick("org.freedesktop.Platform.GL.Debug.default").version is None

    def test_user_scope_and_no_sudo(self):
        raw = self.raw()
        raw["list"] = "org.example.App\t1.0\tflathub\tuser\torg.example.App/x86_64/stable\n"
        raw["apps"] = ["org.example.App"]
        app = by_name(self.rows(raw))["org.example.App"]
        assert app.scope == "user"
        assert app.commands["remove"] == "flatpak uninstall --user org.example.App/x86_64/stable"

    def test_dual_installation_same_app_is_two_instances(self):
        # R03 regression: system+user installs of one app share (source, name)
        # but are distinct installed instances.
        raw = self.raw()
        raw["list"] = ("org.example.App\t1.0\tflathub\tsystem\torg.example.App/x86_64/stable\n"
                       "org.example.App\t1.1\tflathub\tuser\torg.example.App/x86_64/stable\n")
        rows = self.rows(raw)
        assert len(rows) == 2 and len({p.ik() for p in rows}) == 2
        assert {p.ik()[1] for p in rows} == {"system/org.example.App/x86_64/stable",
                                             "user/org.example.App/x86_64/stable"}

    def test_export_in_other_installation_does_not_grant_bins(self):
        # R15 regression: the export was recorded under 'user', the row is 'system'
        raw = self.raw()
        raw["list"] = "org.example.App\t1.0\tflathub\tsystem\torg.example.App/x86_64/stable\n"
        raw["apps"] = ["org.example.App"]
        raw["exports"] = {"system": [], "user": ["org.example.App"]}
        app = by_name(self.rows(raw))["org.example.App"]
        assert app.bins == []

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

    def test_cask_installed_record(self):
        # R23 regression: an installed cask must parse, not AttributeError the
        # whole adapter result. Casks carry `installed` as a version string.
        cask = by_name(pkgs.BrewAdapter(ctx()).parse(self.raw()))["sublime-text"]
        assert cask.version == "1.2.3" and cask.extra["kind"] == "casks"
        assert cask.installed_at == pkgs.iso_from_epoch(1768383225)
        assert cask.commands["remove"] == "brew uninstall --cask sublime-text"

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


class TestUv:
    def raw(self):
        tool_dir = (FIXTURES / "uv" / "tool_dir.txt").read_text().strip()
        return {"list": fixture("uv", "tool_list.txt"), "tool_dir": tool_dir,
                "receipts": json.loads(fixture("uv", "receipts.json"))}

    def _pick(self, name):
        pk = by_name(pkgs.UvAdapter(ctx()).parse(self.raw()))
        if name not in pk:
            pytest.skip(f"uv tool `{name}` not installed on this box")
        return pk[name]

    def test_claude_monitor_entrypoints(self):
        cm = self._pick("claude-monitor")
        assert cm.version == "3.1.0"
        assert "ccm" in cm.bins and "claude-monitor" in cm.bins
        assert cm.path == "/home/wsl/.local/bin/ccm"
        assert cm.installed_at_basis == "mtime:/home/wsl/.local/share/uv/tools/claude-monitor/uv-receipt.toml"
        assert cm.commands == {"remove": "uv tool uninstall claude-monitor", "upgrade": "uv tool upgrade claude-monitor",
                               "info": "uv tool list"}
        assert "claude-monitor" in cm.extra["requirements"]

    def test_aider_records_python(self):
        a = self._pick("aider-chat")
        assert a.origin == "python3.12" and a.extra["python"] == "python3.12"
        assert "aider-chat" in a.extra["requirements"]

    def test_missing_receipt_degrades(self):
        raw = self.raw()
        if "aider-chat" not in raw["receipts"]:
            pytest.skip("aider-chat not installed")
        del raw["receipts"]["aider-chat"]
        pk = by_name(pkgs.UvAdapter(ctx()).parse(raw))
        assert "aider" in pk["aider-chat"].bins
        assert pk["aider-chat"].installed_at is None and pk["aider-chat"].origin is None

    def test_empty_and_malformed(self):
        assert pkgs.UvAdapter(ctx()).parse({**self.raw(), "list": "No tools installed\n", "receipts": {}}) == []
        with pytest.raises(pkgs.AdapterError):
            pkgs.UvAdapter(ctx()).parse({**self.raw(), "list": "- orphan entrypoint\n"})


class TestNpm:
    ROOT = "/home/wsl/.local/opt/node-v24.11.1/lib/node_modules"

    def raw(self):
        return {"ls": fixture("npm", "ls.json"), "root": fixture("npm", "root.txt").strip(),
                "package_jsons": json.loads(fixture("npm", "package_jsons.json"))}

    def _pick(self, name):
        pk = by_name(pkgs.NpmAdapter(ctx()).parse(self.raw()))
        if name not in pk:
            pytest.skip(f"npm `{name}` not installed on this box")
        return pk[name]

    def test_codeburn(self):
        c = self._pick("codeburn")
        assert c.version and "codeburn" in c.bins and c.path == f"{self.ROOT}/codeburn"
        assert c.installed_at_basis == f"mtime:{self.ROOT}/codeburn/package.json"
        assert c.origin == "npm" and c.requested is True and c.extra == {"root": self.ROOT}
        assert c.commands == {"remove": "npm rm -g codeburn", "upgrade": "npm i -g codeburn@latest", "info": "npm view codeburn"}

    def test_scoped_package_with_two_bins(self):
        k = self._pick("@kilocode/cli")
        assert "kilo" in k.bins and "kilocode" in k.bins
        assert k.path == f"{self.ROOT}/@kilocode/cli"

    def test_bundled_not_requested(self):
        pk = by_name(pkgs.NpmAdapter(ctx()).parse(self.raw()))
        assert pk["npm"].requested is False and pk["corepack"].requested is False

    def test_string_bin_field(self):
        raw = self.raw()
        raw["ls"] = json.dumps({"name": "lib", "dependencies": {"solo": {"version": "1.0.0"}}})
        raw["package_jsons"] = {"solo": [json.dumps({"name": "solo", "bin": "cli.js"}), 1.0]}
        pk = by_name(pkgs.NpmAdapter(ctx()).parse(raw))
        assert pk["solo"].bins == ["solo"]

    def test_empty_and_malformed(self):
        assert pkgs.NpmAdapter(ctx()).parse({"ls": '{"name":"lib"}', "root": self.ROOT, "package_jsons": {}}) == []
        with pytest.raises(pkgs.AdapterError):
            pkgs.NpmAdapter(ctx()).parse({"ls": "{", "root": self.ROOT, "package_jsons": {}})


class TestPnpm:
    def test_pnpm_no_dependencies_key(self):
        raw = {"ls": fixture("pnpm", "ls.json"), "root": "/home/wsl/.local/share/pnpm/global/5/node_modules", "package_jsons": {}}
        assert pkgs.PnpmAdapter(ctx()).parse(raw) == []

    def test_pnpm_with_dependencies(self):
        raw = {"ls": json.dumps([{"path": "/g/5", "private": False, "dependencies": {"tsx": {"version": "4.0.0", "from": "tsx"}}}]),
               "root": "/g/5/node_modules", "package_jsons": {"tsx": [json.dumps({"bin": {"tsx": "x.js"}}), 5.0]}}
        pk = by_name(pkgs.PnpmAdapter(ctx()).parse(raw))
        assert pk["tsx"].version == "4.0.0" and pk["tsx"].commands["remove"] == "pnpm rm -g tsx"
        assert pk["tsx"].commands["upgrade"] == "pnpm add -g tsx@latest" and pk["tsx"].origin == "pnpm"


class TestGo:
    def test_gh_binary_metadata(self):
        raw = {"gopath": "/home/wsl/go",
               "bins": {"/home/wsl/go/bin/gh": [fixture("go", "version_m.txt"), 1758620682.0]}}
        pk = by_name(pkgs.GoAdapter(ctx()).parse(raw))
        gh = pk["gh"]
        assert gh.version == "v2.100.0" and gh.origin == "github.com/cli/cli/v2"
        assert gh.extra == {"module": "github.com/cli/cli/v2", "package": "github.com/cli/cli/v2/cmd/gh", "go": "go1.26.8"}
        assert gh.commands["upgrade"] == "go install github.com/cli/cli/v2/cmd/gh@latest"
        assert gh.commands["remove"] == "rm -- '/home/wsl/go/bin/gh'"
        assert gh.commands["info"] == "go version -m '/home/wsl/go/bin/gh'"
        assert gh.bins == ["gh"] and gh.path == "/home/wsl/go/bin/gh"

    def test_non_go_binary_is_skipped(self):
        raw = {"gopath": "/g", "bins": {"/g/bin/x": ["/g/bin/x: not executable file\n", 1.0]}}
        assert pkgs.GoAdapter(ctx()).parse(raw) == []

    def test_empty(self):
        assert pkgs.GoAdapter(ctx()).parse({"gopath": "/g", "bins": {}}) == []


class TestPipx:
    def test_httpie(self):
        pk = by_name(pkgs.PipxAdapter(ctx()).parse({"list": fixture("pipx", "list.json")}))
        h = pk["httpie"]
        assert h.version == "3.2.4" and set(h.bins) == {"http", "https", "httpie"}
        assert h.path == "/home/wsl/.local/bin/http" and h.origin == "Python 3.12.3"
        assert h.commands == {"remove": "pipx uninstall httpie", "upgrade": "pipx upgrade httpie", "info": "pipx list --include-injected"}

    def test_empty_and_malformed(self):
        assert pkgs.PipxAdapter(ctx()).parse({"list": '{"venvs":{}}'}) == []
        with pytest.raises(pkgs.AdapterError):
            pkgs.PipxAdapter(ctx()).parse({"list": "nope"})


class TestWebi:
    OPT = "/home/wsl/.local/opt"

    def raw(self):
        s = json.loads(fixture("webi", "symlinks.json"))
        return {"opt": self.OPT, "entries": json.loads(fixture("webi", "opt_entries.json")),
                "symlinks": s["symlinks"],
                "resolved": {link: os.path.realpath(link) for link in s["symlinks"]},
                "link_mtimes": s["link_mtimes"]}

    def _pick(self, name):
        # Fixtures are checked in; parse is pure, so no skip is warranted.
        return by_name(pkgs.WebiAdapter(ctx()).parse(self.raw()))[name]

    def _pick_any(self):
        return by_name(pkgs.WebiAdapter(ctx()).parse(self.raw()))

    def test_lsd_active_version_via_symlink(self):
        lsd = self._pick("lsd")
        assert lsd.bins and lsd.path.startswith("/home/wsl/.local/bin/")
        assert lsd.origin == "webi" and lsd.extra["active"] is True
        assert lsd.extra["dir"].startswith("lsd-v")
        assert lsd.commands["remove"].startswith("rm -- ")
        assert lsd.commands["upgrade"] == "webi lsd"
        assert lsd.commands["info"].startswith("ls -la ")

    def test_gh_has_two_versions_and_active_is_the_linked_one(self):
        gh = self._pick("gh")
        assert gh.extra["versions"] == ["2.83.1", "2.100.0"]
        assert gh.extra["active"] is True and gh.version == "2.100.0"

    def test_unlinked_version_falls_back_to_highest(self):
        raw = self.raw()
        raw["symlinks"] = {}
        raw["resolved"] = {}
        raw["link_mtimes"] = {}
        pk = by_name(pkgs.WebiAdapter(ctx()).parse(raw))
        # with no launchers linked, every record falls back to the highest
        # version and none reports an active install
        assert pk and all(p.extra["active"] is False for p in pk.values())

    def test_alias_chain_launcher_attributes_to_versioned_root(self):
        # R16 regression: a launcher into opt/tool/bin/tool, where opt/tool is
        # itself a symlink to tool-v1.0, must attribute to the versioned dir.
        raw = {"opt": self.OPT, "entries": {"tool-v1.0": 1.0, "tool-v2.0": 2.0},
               "symlinks": {"/home/wsl/.local/bin/tool": f"{self.OPT}/tool/bin/tool"},
               "resolved": {"/home/wsl/.local/bin/tool": f"{self.OPT}/tool-v1.0/bin/tool"},
               "link_mtimes": {"/home/wsl/.local/bin/tool": 100.0}}
        tool = by_name(pkgs.WebiAdapter(ctx()).parse(raw))["tool"]
        assert tool.version == "1.0" and tool.extra["active"] is True
        assert tool.bins == ["tool"] and tool.extra["dir"] == "tool-v1.0"

    def test_bare_toolchain_dirs_ignored(self):
        pk = self._pick_any()
        assert all(p.extra["dir"].count("-v") >= 1 for p in pk.values())

    def test_empty(self):
        assert pkgs.WebiAdapter(ctx()).parse({"opt": self.OPT, "entries": {}, "symlinks": {}, "link_mtimes": {}}) == []


class TestLoose:
    def raw(self):
        return json.loads(fixture("loose", "entries.json"))

    def find(self, rows, path):
        return [p for p in rows if p.path == path][0]

    @pytest.mark.parametrize("head,link,kind", [
        ("7f454c46", False, "elf"), ("23212f75", False, "script"), ("4d5a9000", False, "windows-pe"),
        ("", True, "symlink"), ("7f454c46", True, "elf"), ("0000", False, "other"),
    ])
    def test_sniff_kind(self, head, link, kind):
        assert pkgs.sniff_kind(bytes.fromhex(head), link) == kind

    def test_unclaimed_elf_listed(self):
        c = ctx()
        rows = pkgs.LooseAdapter(c).parse(self.raw())
        uv = self.find(rows, "/home/wsl/.local/bin/uv")
        assert uv.name == "uv" and uv.version is None and uv.bins == ["uv"] and uv.scope == "user"
        assert uv.extra["kind"] == "elf" and uv.origin is None
        assert uv.commands == {"remove": "rm -- '/home/wsl/.local/bin/uv'", "info": "file '/home/wsl/.local/bin/uv'"}
        assert uv.installed_at_basis == "mtime:/home/wsl/.local/bin/uv"

    def test_claimed_paths_are_skipped(self):
        c = ctx()
        c.claimed.add("/home/wsl/.local/bin/uv")
        rows = pkgs.LooseAdapter(c).parse(self.raw())
        assert not [p for p in rows if p.path == "/home/wsl/.local/bin/uv"]

    def test_symlink_origin_is_target(self):
        rows = pkgs.LooseAdapter(ctx()).parse(self.raw())
        claude = self.find(rows, "/home/wsl/.local/bin/claude")
        assert claude.origin.startswith("/home/wsl/.local/share/claude/versions/")
        assert claude.extra["target"] == claude.origin

    def test_loose_dangling_symlink(self):
        rows = pkgs.LooseAdapter(ctx()).parse(self.raw())
        cagent = self.find(rows, "/usr/local/bin/cagent")
        assert cagent.extra["kind"] == "symlink" and cagent.origin is not None and cagent.scope == "system"

    def test_windows_pe(self):
        rows = pkgs.LooseAdapter(ctx()).parse(self.raw())
        if not any(p.path == "/home/wsl/.local/bin/goose.exe" for p in rows):
            pytest.skip("goose.exe not on this box")
        assert self.find(rows, "/home/wsl/.local/bin/goose.exe").extra["kind"] == "windows-pe"

    def test_probe_version_used_when_present(self):
        raw = {"entries": [{"path": "/x/bin/t", "is_symlink": False, "target": None, "mtime": 1.0, "head": "7f454c46", "version": "t 9.9"}]}
        assert pkgs.LooseAdapter(ctx()).parse(raw)[0].version == "t 9.9"

    def test_empty(self):
        assert pkgs.LooseAdapter(ctx()).parse({"entries": []}) == []


class TestDeclarative:
    def json_spec(self):
        return {"label": "mise", "requires": "mise", "scope": "user", "list": "mise ls --json", "format": "json",
                "items": ".", "name": "$key", "version": "0.version",
                "remove": "mise uninstall {name}", "upgrade": "mise upgrade {name}", "info": "mise ls {name}"}

    def lines_spec(self):
        return {"label": "pipx", "requires": "pipx", "scope": "user", "list": "pipx list --short", "format": "lines",
                "regex": r"^(?P<name>\S+)\s+(?P<version>\S+)$", "remove": "pipx uninstall {name}"}

    def test_json_dict_keyed_items(self):
        a = pkgs.DeclarativeAdapter(ctx(), "mise", self.json_spec())
        rows = a.parse({"list": json.dumps({"node": [{"version": "22.1.0"}], "go": [{"version": "1.23"}]})})
        pk = by_name(rows)
        assert pk["node"].version == "22.1.0" and pk["node"].source == "mise" and pk["node"].requested is True
        assert pk["node"].commands == {"remove": "mise uninstall node", "upgrade": "mise upgrade node", "info": "mise ls node"}
        assert pk["node"].installed_at is None and pk["node"].installed_at_basis == "unknown" and pk["node"].bins == []

    def test_json_list_items_with_paths(self):
        spec = {**self.json_spec(), "items": "tools", "name": "id", "version": "ver"}
        a = pkgs.DeclarativeAdapter(ctx(), "x", spec)
        pk = by_name(a.parse({"list": json.dumps({"tools": [{"id": "a", "ver": "1"}, {"id": "b", "ver": "2"}]})}))
        assert pk["a"].version == "1" and pk["b"].version == "2"

    def test_lines_regex(self):
        a = pkgs.DeclarativeAdapter(ctx(), "pipx", self.lines_spec())
        pk = by_name(a.parse({"list": "httpie 3.2.4\nblack 24.1.0\n\n"}))
        assert pk["black"].version == "24.1.0" and pk["black"].commands == {"remove": "pipx uninstall black"}

    def test_lines_regex_with_path_group(self):
        spec = {**self.lines_spec(), "regex": r"^(?P<name>\S+)\s+(?P<version>\S+)\s+(?P<path>\S+)$"}
        pk = by_name(pkgs.DeclarativeAdapter(ctx(), "p", spec).parse({"list": "t 1.0 /opt/t/bin/t\n"}))
        assert pk["t"].path == "/opt/t/bin/t"

    def test_nonmatching_lines_are_skipped_not_fatal(self):
        a = pkgs.DeclarativeAdapter(ctx(), "pipx", self.lines_spec())
        assert [p.name for p in a.parse({"list": "header line here\nhttpie 3.2.4\n"})] == ["httpie"]

    def test_bad_json_is_adapter_error(self):
        with pytest.raises(pkgs.AdapterError):
            pkgs.DeclarativeAdapter(ctx(), "mise", self.json_spec()).parse({"list": "{"})

    def test_available_uses_requires(self):
        assert pkgs.DeclarativeAdapter(ctx(), "x", {**self.json_spec(), "requires": "sh"}).available() is True
        assert pkgs.DeclarativeAdapter(ctx(), "x", {**self.json_spec(), "requires": "no-such-bin-zz"}).available() is False
        assert pkgs.DeclarativeAdapter(ctx(), "x", {k: v for k, v in self.json_spec().items() if k != "requires"}).available() is True


def test_dotted_get():
    obj = {"a": [{"b": 1}], "c": {"d": "x"}}
    assert pkgs.dotted_get(obj, ".") is obj
    assert pkgs.dotted_get(obj, "a.0.b") == 1
    assert pkgs.dotted_get(obj, "c.d") == "x"
    assert pkgs.dotted_get(obj, "c.zzz") is None
    assert pkgs.dotted_get(obj, "a.5") is None


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v"]))
