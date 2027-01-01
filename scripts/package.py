"""Prepare the offline Winc package or write release metadata for Winc Registry."""

import hashlib
import json
import shutil
import sys
import zipfile
from pathlib import Path

PLUGIN = Path("plugins/oime-imc")
MANIFEST = PLUGIN / "plugin.json"
PROGRAM = "winc-imc"
COMMAND = "${plugin:dir}/.winc-bin/" + PROGRAM
TARGETS = ("macos-arm64", "macos-x64", "linux-arm64", "linux-x64")


def write_manifest(path, manifest):
    path.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def offline(manifest, folder):
    shutil.copytree(PLUGIN, folder, ignore=shutil.ignore_patterns(".*"))
    (folder / "bin").mkdir()
    shutil.copy2(PLUGIN / ".winc-bin" / PROGRAM, folder / "bin" / PROGRAM)
    main = manifest["main"]
    main.pop("binaries", None)
    main["command"] = "${plugin:dir}/bin/" + PROGRAM
    for permission in manifest["permissions"]:
        if permission.get("command") == COMMAND:
            permission["command"] = main["command"]
    write_manifest(folder / "plugin.json", manifest)


def release(manifest, repository, tag):
    if tag != "v" + manifest["version"]:
        raise ValueError("Release tag must match the plugin version")
    if set(manifest["platforms"]) != {"macos", "linux"} or manifest["main"]["command"] != COMMAND:
        raise ValueError("Unexpected plugin platforms or entry point")
    binaries = {}
    for target in TARGETS:
        path = Path("dist") / f"{PROGRAM}-{target}.zip"
        size = path.stat().st_size
        if not 0 < size <= 256 * 1024 * 1024:
            raise ValueError(f"Invalid archive size: {path}")
        with zipfile.ZipFile(path) as archive:
            if archive.namelist() != [PROGRAM]:
                raise ValueError(f"Expected only {PROGRAM} in {path}")
            info = archive.getinfo(PROGRAM)
            if not info.file_size or not (info.external_attr >> 16) & 0o111:
                raise ValueError(f"Invalid executable in {path}")
            program = archive.read(PROGRAM)
        package = path.with_name(f"{manifest['id']}-{manifest['version']}-{target}.zip")
        with zipfile.ZipFile(package) as archive:
            local = json.loads(archive.read("plugin.json"))
            if (
                local["id"] != manifest["id"]
                or local["version"] != manifest["version"]
                or "binaries" in local["main"]
                or archive.read("bin/" + PROGRAM) != program
            ):
                raise ValueError(f"Offline package does not match {path}")
        # Keep download URLs pinned by older registry manifests distinct.
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        path = path.rename(path.with_name(f"{path.stem}-{digest[:12]}.zip"))
        binaries[target] = {
            "url": f"https://github.com/{repository}/releases/download/{tag}/{path.name}",
            "sha256": digest,
            "size": size,
        }
    manifest["main"]["binaries"] = binaries
    write_manifest(MANIFEST, manifest)


if __name__ == "__main__":
    plugin = json.loads(MANIFEST.read_text(encoding="utf-8"))
    if len(sys.argv) == 3 and sys.argv[1] == "offline":
        offline(plugin, Path(sys.argv[2]))
    elif len(sys.argv) == 4 and sys.argv[1] == "release":
        release(plugin, sys.argv[2], sys.argv[3])
    else:
        sys.exit("Usage: package.py offline DIRECTORY | release OWNER/REPO vVERSION")
