"""Register and run fixture generation extensions without invoking real providers."""
import hashlib
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile


def file_sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def pilot(cpt):
    terminal = runpy.run_path(str(Path(__file__).with_name("project-pilot.py")))["terminal"]
    with tempfile.TemporaryDirectory(prefix="cpt-generation-registry-") as temp:
        base = Path(temp).resolve()
        folder = base / "tree" / "design"
        (folder / "work").mkdir(parents=True)
        (folder.parent / ".cpt-root.toml").touch()
        config = base / "config"
        config.mkdir()
        env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
        env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(base / "state"))

        def cli(*args, succeeds=True):
            result = subprocess.run([cpt, *args], cwd=folder, env=env, capture_output=True, text=True, timeout=20)
            assert (result.returncode == 0) == succeeds, (args, result.stderr, result.stdout)
            return json.loads(result.stdout) if succeeds else result.stderr

        def registry(*args, **kwargs):
            return cli("ext", "generation", *args, **kwargs)

        fixture = base / "fake-generator"
        fixture.write_text('#!/bin/sh\nprintf "%s" "fixture-generated" > "$2"\n')
        fixture.chmod(0o700)
        ids = {"comfyui": "comfy-image", "model-tool": "model-video", "http-api": "api-music"}
        manifests = {}
        for (backend, extension), operation in zip(ids.items(), ["image", "video", "music"]):
            path = base / f"{extension}.json"
            manifest = {"schema": "cpt.generation-extension/1", "id": extension, "backend": backend,
                        "capability": operation, "network": backend == "http-api",
                        "transport": {"kind": "command", "argv": [str(fixture), "{in}", "{out}"],
                                      "sha256": file_sha(fixture)}}
            path.write_text(json.dumps(manifest))
            checked = registry("check", path)
            assert checked["sha256"] == file_sha(path) and checked["backend"] == backend
            assert "at a terminal" in registry("register", path, checked["sha256"], succeeds=False)
            terminal([cpt, "ext", "generation", "register", path, checked["sha256"]], folder, env)
            manifests[backend] = path
        assert all(not item["accepted"] for item in registry("list")["items"])

        path = manifests["comfyui"]
        terminal([cpt, "ext", "generation", "register", path, file_sha(path)], folder, env)
        assert len(registry("list")["items"]) == 3
        terminal([cpt, "ext", "generation", "register", path, "0" * 64], folder, env, expected=False)

        label = folder / ".label.toml"
        label.write_text('compartment = "design"\nallow = ["comfy-image"]\n')
        (folder / "work/prompt.txt").write_text("a synthetic prompt")
        args = ["generate", "image", "--json", "work/prompt.txt", "-o", "work/image.png", "--engine", "comfy-image"]
        assert "pending approval" in cli(*args, succeeds=False)
        assert not (folder / "work/image.png").exists()
        terminal([cpt, "ext", "accept"], folder, env)
        assert all(item["accepted"] for item in registry("list")["items"])
        engines = cli("engines", ".")["items"]
        assert {e["name"] for e in engines if e["name"] in ids.values()} == set(ids.values())

        label.write_text('compartment = "design"\nallow = []\n')
        assert "allow list" in cli(*args, succeeds=False)
        label.write_text('compartment = "design"\nallow = ["comfy-image"]\n')
        cli(*args)
        assert (folder / "work/image.png").read_text() == "fixture-generated"

        label.write_text('compartment = "design"\nallow = ["comfy-image", "model-video", "api-music"]\n')
        for capability, out, engine in [("video", "video.mp4", "model-video"), ("music", "audio.wav", "api-music")]:
            cli("generate", capability, "--json", "work/prompt.txt", "-o", f"work/{out}", "--engine", engine)
            assert (folder / "work" / out).read_text() == "fixture-generated"

        installed = config / "generation-extensions" / "comfy-image.json"
        original = installed.read_bytes()
        installed.write_bytes(original + b"\n")
        assert "pending approval" in cli(*args, succeeds=False)
        installed.write_bytes(original)

        fixture.write_text('#!/bin/sh\nprintf "changed" > "$2"\n')
        result = subprocess.run([cpt, "ext", "check"], cwd=folder, env=env, capture_output=True, text=True, timeout=20)
        assert result.returncode != 0 and "pinned" in result.stdout
        cli("generate", "image", "work/prompt.txt", "-o", "work/forbidden.png",
            "--engine", "comfy-image", succeeds=False)
        assert not (folder / "work/forbidden.png").exists()
        return {"registered": sorted(ids), "accepted": 3, "fixture_generation": "passed",
                "pending": "refused", "scope_denied": "refused", "changed_executable": "refused"}


if __name__ == "__main__":
    print(json.dumps(pilot(Path(sys.argv[1]).resolve()), indent=2))
