"""Exercise the packaged console and stdio contract without contacting a desktop."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time


def invoke(exe, *args, code=0):
    run = subprocess.run([exe, *args, "--json"], capture_output=True, timeout=10)
    assert run.returncode == code, (args[:3], run.returncode, run.stdout, run.stderr)
    data = json.loads(run.stdout)
    assert data["schema_version"] == 1 and data["warnings"] == []
    assert ("result" in data) == (not code) and ("error" in data) == bool(code)
    return data.get("result", data.get("error"))


def smoke(exe, expect_release_developer=False):
    version = invoke(exe, "version")
    assert version["protocol"] == 1
    for scope, expected in [("config", "config show"), ("config show", "config show"),
                            ("config apply", "--absence-ms"), ("monitor watch", "--format ndjson"),
                            ("mcp serve", "--stdio"), ("firmware plan", "firmware plan")]:
        help_text = subprocess.check_output([exe, *scope.split(), "--help"], timeout=5, text=True)
        assert expected in help_text and "camera list" not in help_text
    assert subprocess.run([exe, "unknown", "--help"], capture_output=True, timeout=5).returncode == 2
    for args, guidance in [(("oled", "edit", "--change", "{invalid"), "oled options"),
                           (("review", "status", "--request", "bogus"), "32")]:
        error = invoke(exe, *args, code=2)
        assert error["code"] == "invalid" and guidance in error["message"], error
        text = subprocess.run([exe, *args], capture_output=True, text=True, timeout=10)
        assert text.returncode == 2 and guidance in text.stderr and args[-1] not in text.stderr
    plan = invoke(exe, "firmware", "plan")
    assert plan["targets"] == ["esp32s3", "esp32c3"] and not plan["automatic_write"] and not plan["board_identified"]
    doctor = invoke(exe, "doctor")
    assert doctor["desktop_present"] and doctor["helper_present"] and not doctor["devices_probed"]
    with tempfile.TemporaryDirectory() as tmp:
        copy = Path(tmp) / exe.name
        shutil.copyfile(exe, copy)
        copy.chmod(0o700)
        (copy.parent / "setup").mkdir()
        report = json.loads(subprocess.check_output([copy, "doctor", "--json"], timeout=10))
        assert report["result"]["firmware_setup"] == "invalid"
        assert len(report["warnings"]) == 1 and "firmware verify" in report["warnings"][0]
        for action in ("inspect", "verify"):
            assert invoke(copy, "firmware", action, code=9)["code"] == "mismatch"
    if (exe.parent / "setup").is_dir() or (sys.platform == "darwin" and (exe.parents[3] / "setup").is_dir()):
        assert doctor["firmware_setup"] == "index_verified"
        assert invoke(exe, "firmware", "inspect")["index_verified"]
        assert invoke(exe, "firmware", "verify")["payloads_verified"] == ["esp32s3", "esp32c3"]
    else:
        assert doctor["firmware_setup"] == "omitted"
        for action in ("inspect", "verify"):
            error = invoke(exe, "firmware", action, code=4)
            assert error["code"] == "unavailable" and not error["retryable"] and "host-only" in error["message"]
    assert len(invoke(exe, "effect", "list")["effects"]) == 8
    commands = invoke(exe, "capabilities")["commands"]
    assert len(commands) == len({c["command"] for c in commands})
    if expect_release_developer:
        expected = sys.platform == "win32"
        developer = {c["command"]: c for c in commands if c["command"].startswith("developer ")}
        assert set(developer) == {"developer events", "developer events mcp", "developer stream"}
        assert all(item["supported"] == expected and item["class"] == "read"
                   and not item["mcp_request_review"] for item in developer.values())
        assert {name for name, item in developer.items() if item["mcp"]} == (
            {"developer events mcp"} if expected else set())
    for args in (["config", "apply", "--absence-ms", "999"],
                 ["alert", "plan", "--lead-seconds", "3601"],
                 ["input", "switch", "--slot", "7"],
                 ["monitor", "start", "--yes"],
                 ["review", "status", "--request", "none"],
                 ["display", "awake", "acquire", "--seconds", "901"],
                 ["display", "awake", "release", "--lease", "x"],
                 ["monitor", "resume", "--yes"], ["mcp", "serve", "--stdio", "--policy", "write"]):
        assert invoke(exe, *args, code=2)["code"] == "invalid"
    assert invoke(exe, "firmware", "flash", "--yes", code=2)["code"] == "invalid"
    if sys.platform=="win32":
        assert all(item["class"]=="guided_handoff" and not item["mcp"]
                   for item in commands if item["command"] in {"firmware flash","tune apply","firmware recover"})

    def request(method, number, **params):
        return dict(jsonrpc="2.0", method=method, id=number, params=params)

    frames = [
        request("tools/list", 0),
        request("initialize", 1, protocolVersion="2025-06-18", capabilities={},
                clientInfo={"name": "smoke", "version": "1"}),
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        request("tools/list", 2),
        request("tools/call", 3, name="pressense_version", arguments={}),
        request("tools/call", 4, name="pressense_monitor_pause"),
        request("tools/call", 5, name="pressense_version", arguments={"path": "unexpected"}),
    ]
    payload = "\n".join(map(json.dumps, frames)) + "\n" + "x" * 65537 + "\n"
    proc = subprocess.run([exe, "mcp", "serve", "--stdio"], capture_output=True, check=True,
                          input=payload.encode(), timeout=10)
    rows = list(map(json.loads, proc.stdout.splitlines()))
    assert len(rows) == 7 and rows[0]["error"]["code"] == -32002
    assert rows[1]["result"]["protocolVersion"] == "2025-06-18"
    tools = rows[2]["result"]["tools"]
    assert {t["name"] for t in tools} == {
        ("pressense_developer_events" if c["command"] == "developer events mcp"
         else "pressense_" + c["command"].replace(" ", "_")) for c in commands if c["mcp"]}
    assert all(t["annotations"]["readOnlyHint"] and not t["inputSchema"]["additionalProperties"]
               and t["outputSchema"]["type"] == "object" for t in tools)
    assert rows[3]["result"]["structuredContent"]["result"] == version
    assert [r["error"]["code"] for r in rows[4:]] == [-32602, -32602, -32600]
    opted = subprocess.run([exe, "mcp", "serve", "--stdio", "--policy", "request-review"],
                           capture_output=True, check=True, input=payload.encode(), timeout=10)
    review_rows = list(map(json.loads, opted.stdout.splitlines()))
    review_tools = review_rows[2]["result"]["tools"]
    writes = {t["name"] for t in review_tools if not t["annotations"]["readOnlyHint"]}
    assert writes == ({
        "pressense_config_apply", "pressense_alert_apply", "pressense_oled_enable",
        "pressense_oled_disable", "pressense_oled_setup", "pressense_oled_edit",
        "pressense_display_list", "pressense_hdr_edit", "pressense_hdr_setup",
    } if sys.platform == "win32" else set())
    assert review_rows[4]["error"]["code"] == -32602
    if sys.platform == "win32":
        names = {t["name"] for t in tools}
        assert "pressense_oled_options" in names and "pressense_oled_edit" not in names
        assert {"pressense_hdr_options", "pressense_hdr_status"} <= names
        assert not {"pressense_hdr_edit", "pressense_hdr_setup"} & names
        edit = next(t for t in review_tools if t["name"] == "pressense_oled_edit")
        variants = edit["inputSchema"]["properties"]["change"]["oneOf"]
        assert {item["properties"]["op"]["const"] for item in variants} == {
            "screen", "remove_screen", "rule", "update_rule", "remove_rule", "policy", "app", "app_mode", "override", "shortcut"}
        assert all(not item["additionalProperties"] for item in variants)
    print("CLI and MCP contract passed", version, len(tools), "read-only tools", len(writes), "optional proposals")


def paired(exe, fixture, oled=False):
    # A Rust test executable is the only permitted server. Never use the installed directory.
    assert sys.platform == "win32" and fixture.name.startswith("pressense_desktop-")
    with tempfile.TemporaryDirectory() as path:
        root = Path(path) / "Package"
        root.mkdir()
        server = root / "pressense-desktop.exe"
        client = root / "pressensectl.exe"
        shutil.copyfile(fixture, server)
        shutil.copyfile(exe, client)
        shutil.copyfile(exe.with_name("pressense.exe"), root / "pressense.exe")
        invoke(client, "monitor", "status", code=4)
        env = dict(os.environ, PRESSENSE_TEST_CONTROL="1")
        if oled == "full":
            env["PRESSENSE_TEST_OLED_FULL"] = "1"
        # Windows may pass a different path spelling to an app launcher.
        # Keep the CLI at the original path, and exercise both directions of peer checking.
        launch = server
        if oled == "full":
            alternate = root.with_name("package") / server.name
            if alternate.exists() and alternate.samefile(server):
                launch = alternate
            else:
                print("Skipped mixed-case pairing on a case-sensitive temporary directory.")
        proc = subprocess.Popen([launch, "--exact", "app::desktop_control::paired_transport_fixture",
                                 "--nocapture"], cwd=root, env=env)
        try:
            for _ in range(100):
                if proc.poll() is not None:
                    raise AssertionError("fixture exited early")
                if subprocess.run([client, "status"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=6).returncode == 0:
                    break
                time.sleep(.05)
            else:
                raise AssertionError("No reply from the isolated Windows owner. Check that both "
                                     "processes use the same standard-user session, the build IDs "
                                     "match and the sandbox permits local named pipes.")
            assert invoke(client, "monitor", "status")["monitor"] == "running"
            if oled == "full":
                other = root.parent / "Other"
                other.mkdir()
                for foreign in (other / client.name, root / "renamed.exe"):
                    shutil.copyfile(client, foreign)
                    assert invoke(foreign, "status", code=4)["code"] == "unavailable"
                alias = other / "Link" / client.name
                alias.parent.mkdir()
                try:
                    alias.symlink_to(client)
                except OSError as exc:
                    print("Skipped executable reparse test. Link unavailable", exc.winerror)
                else:
                    assert invoke(alias, "status", code=4)["code"] == "unavailable"
                    print("Executable-level redirect rejected.")
                if str(launch) != str(server):
                    print("Mixed-case package paired.")
                print("Adjacent installation and renamed client rejected.")
            choices = invoke(client, "oled", "options")
            assert not choices["live_verified"] and choices["screens"] == [] and len(choices["rules"]) == (32 if oled == "full" else 0)
            assert "private" not in json.dumps(choices)
            assert not choices["shortcut_assigned"]
            invoke(client, "oled", "edit", "--change", json.dumps({"op": "shortcut", "chord": "Alt+Tab"}), code=2)
            invoke(client, "oled", "edit", "--change", json.dumps({"op": "shortcut", "chord": "Ctrl+Alt+K", "approve": True}), code=2)
            if oled:
                change = {"op": "rule", "exe": "player.exe", "foreground": True, "pause": True}
                calls = [
                    {"jsonrpc": "2.0", "method": "initialize", "id": 1,
                     "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "local", "version": "1"}}},
                    {"jsonrpc": "2.0", "method": "notifications/initialized"},
                    {"jsonrpc": "2.0", "method": "tools/call", "id": 2,
                     "params": {"name": "pressense_oled_edit", "arguments": {"change": change}}},
                    {"jsonrpc": "2.0", "method": "tools/call", "id": 3,
                     "params": {"name": "pressense_oled_options", "arguments": {}}},
                ]
                for policy in ("read-only", "request-review"):
                    payload = "".join(json.dumps(call) + "\n" for call in calls)
                    response = subprocess.check_output([client, "mcp", "serve", "--stdio", "--policy", policy],
                                                       input=payload.encode(), timeout=12)
                    assert b"player.exe" not in response
                    _, edit, read = map(json.loads, response.splitlines())
                    assert read["result"]["structuredContent"]["result"] == choices
                    if oled == "full":
                        responses = []
                        for name in ("private0.exe", "unknown0.exe"):
                            issue = dict(change, exe=name)
                            error = invoke(client, "oled", "edit", "--change", json.dumps(issue), code=5)
                            assert name not in json.dumps(error)
                            reply = subprocess.check_output([client, "mcp", "serve", "--stdio", "--policy", policy],
                                input=payload.replace("player.exe", name).encode(), timeout=12)
                            assert name.encode() not in reply
                            _, denied, unchanged = map(json.loads, reply.splitlines())
                            assert unchanged["result"]["structuredContent"]["result"] == choices
                            assert "error" in denied or denied["result"]["isError"]
                            responses.append((error, denied))
                        assert responses[0] == responses[1]
                    elif policy == "read-only":
                        assert edit["error"]["code"] == -32602
                    else:
                        pending = edit["result"]["structuredContent"]["result"]
                        assert pending["state"] == "pending"
                        assert invoke(client, "review", "status", "--request", pending["request"]) == pending
                invoke(client, "oled", "edit", "--change", json.dumps(change), code=5)
                assert invoke(client, "oled", "options") == choices
                invoke(client, "monitor", "pause")
                invoke(client, "monitor", "resume")
                return
            summary = invoke(client, "oled", "status")
            assert not summary["enabled"] and not summary["monitoring"] and summary["rules"] == 0
            assert invoke(client, "config", "validate")["valid"]
            plan = invoke(client, "config", "plan", "--absence-ms", "17000")
            assert plan["proposed"] == 17000 and plan["changed"]
            invoke(client, "config", "apply", "--absence-ms", "17000", code=5)
            assert invoke(client, "config", "show")["absence_ms"] == plan["current"]
            for name in ("display group plan", "saver plan", "lock plan", "firmware plan"):
                result = invoke(client, *name.split())
                assert result and not result.get("automatic_write", False)
            review = invoke(client, "monitor", "stop")
            assert review["state"] == "pending"
            assert invoke(client, "review", "status", "--request", review["request"]) == review
            invoke(client, "camera", "list", code=5)
            assert invoke(client, "monitor", "status")["monitor"] == "running"
            assert invoke(client, "radar", "replay")["events"] > 0
            original = root / "pressense.exe"
            original.rename(root / "engine.exe")
            original.write_bytes(b"invalid")
            invoke(client, "radar", "replay", code=9)
            for _ in range(2):
                assert invoke(client, "monitor", "pause")["monitor"] == "paused"
            awake = ["display", "awake"]
            lease = invoke(client, *awake, "acquire", "--seconds", "20")["lease"]
            assert invoke(client, *awake, "status")["requested"]
            invoke(client, *awake, "release", "--lease", "0"*32, code=5)
            invoke(client, *awake, "acquire", "--seconds", "5", code=5)
            assert not invoke(client, *awake, "release", "--lease", lease)["requested"]
            assert invoke(client, "monitor", "status")["monitor"] == "paused"
            for _ in range(2):
                assert invoke(client, "monitor", "resume")["monitor"] == "running"
            invoke(client, *awake, "acquire", "--seconds", "1")
            time.sleep(1.2)
            assert not invoke(client, *awake, "status")["requested"]
            events = subprocess.check_output([client, "monitor", "watch", "--format", "ndjson",
                                              "--count", "2"], timeout=10)
            assert [json.loads(line)["sequence"] for line in events.splitlines()] == [1, 2]
        finally:
            (root / "finish").touch()
            proc.wait(timeout=10)
            assert proc.returncode == 0
        print("Windows paired transport and fake display request passed")


if __name__ == "__main__":
    expect_release_developer = "--release-developer-contract" in sys.argv[1:]
    if expect_release_developer:
        sys.argv.remove("--release-developer-contract")
    binary = Path(sys.argv[1]).resolve()
    smoke(binary, expect_release_developer)
    if len(sys.argv) == 4 and sys.platform == "win32":
        probe = Path(sys.argv[3]).resolve()
        mode = subprocess.check_output([probe], text=True, timeout=10).strip()
        if mode == "standard":
            paired(binary, Path(sys.argv[2]).resolve())
            paired(binary, Path(sys.argv[2]).resolve(), oled=True)
            paired(binary, Path(sys.argv[2]).resolve(), oled="full")
            print("MCP OLED proposal awaited desktop consent and left the fixture untouched")
        elif mode == "elevated":
            # The native probe checked the actual endpoint guard. No owner runs here.
            with tempfile.TemporaryDirectory() as path:
                client = Path(path) / "pressensectl.exe"
                shutil.copyfile(binary, client)
                assert invoke(client, "monitor", "status", code=4)["code"] == "unavailable"
            print("Windows elevated IPC rejection passed. Positive pairing requires "
                  "a separate standard-user run and was not exercised here.")
        else:
            raise AssertionError("Windows control identity probe returned an unknown mode")
    elif len(sys.argv) == 3:
        paired(binary, Path(sys.argv[2]).resolve())
    elif len(sys.argv) != 2:
        raise SystemExit("Expected console [Windows test owner [identity probe]]")
