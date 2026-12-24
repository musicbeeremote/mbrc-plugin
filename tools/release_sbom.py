import hashlib
import json
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path


def add_rust(components, edges, binary, package):
    tree = subprocess.check_output(
        [
            "cargo",
            "tree",
            "--color",
            "never",
            "--locked",
            "--target",
            "i686-pc-windows-msvc",
            "-p",
            package,
            "--edges",
            "normal,no-proc-macro",
            "--prefix",
            "depth",
            "--format",
            "{p}|{l}",
        ],
        text=True,
    )
    inventory = {binary}
    parents = [binary]
    for line in tree.splitlines():
        depth, name, version, license_name = re.fullmatch(
            r"(\d+)([\w-]+) v(\S+)[^|]*\|(.*)", line.removesuffix(" (*)")
        ).groups()
        depth = int(depth)
        local = name.startswith("mbrc-")
        ref = f"{binary}:{name}@{version}" if local else f"pkg:cargo/{name}@{version}"
        component = {
            "type": "library",
            "name": name,
            "version": version,
            "bom-ref": ref,
        }
        if not local:
            component["purl"] = ref
        if license_name:
            component["licenses"] = [{"license": {"name": license_name}}]
        components[ref] = component
        inventory.add(ref)
        edges[parents[depth]].add(ref)
        parents[depth + 1 :] = [ref]
    return inventory


def add_managed(components, edges):
    assets = json.loads(Path("packages/plugin/obj/project.assets.json").read_bytes())
    (target,) = (value for key, value in assets["targets"].items() if "/" not in key)
    (framework,) = assets["project"]["frameworks"].values()
    runtime = {}
    for key, entry in target.items():
        if not any(path.endswith(".dll") for path in entry.get("runtime", {})):
            continue
        name, version = key.split("/")
        ref = f"pkg:nuget/{name}@{version}"
        runtime[name] = ref
        components[ref] = {
            "type": "library",
            "name": name,
            "version": version,
            "bom-ref": ref,
            "purl": ref,
        }
    for key, entry in target.items():
        name = key.split("/")[0]
        if name in runtime:
            edges[runtime[name]].update(
                runtime[dep] for dep in entry.get("dependencies", {}) if dep in runtime
            )
            if name in framework["dependencies"]:
                edges["mb_remote.dll"].add(runtime[name])


def reachable(graph, root):
    seen = set()
    pending = [root]
    while pending:
        ref = pending.pop()
        if ref not in seen:
            seen.add(ref)
            pending.extend(graph[ref])
    return seen


def validate(bom):
    root = bom["metadata"]["component"]["bom-ref"]
    refs = {item["bom-ref"] for item in bom["components"]} | {root}
    graph = {edge["ref"]: edge["dependsOn"] for edge in bom["dependencies"]}
    if len(refs) != len(bom["components"]) + 1 or refs != graph.keys():
        raise ValueError("Invalid component references")
    seen = reachable(graph, root)
    if seen != refs:
        raise ValueError(f"Unreachable components: {refs - seen}")
    for ecosystem in ("cargo", "nuget", "npm"):
        if not any(ref.startswith(f"pkg:{ecosystem}/") for ref in refs):
            raise ValueError(f"Missing {ecosystem} inventory")


def generate(version, web, dist):
    bom = json.loads(web.read_bytes())
    web_app = bom["metadata"]["component"]
    components = {item["bom-ref"]: item for item in [web_app, *bom["components"]]}
    edges = defaultdict(set)
    for edge in bom["dependencies"]:
        edges[edge["ref"]].update(edge["dependsOn"])
    root = "musicbee-remote"
    bom["metadata"] = {
        "timestamp": bom["metadata"]["timestamp"],
        "lifecycles": [{"phase": "build"}],
        "component": {
            "type": "application",
            "name": "MusicBee Remote",
            "version": version,
            "bom-ref": root,
        },
    }
    for binary in ("mb_remote.dll", "mbrc_core.dll", "mbrc-helper.exe"):
        digest = hashlib.sha256((dist / binary).read_bytes()).hexdigest()
        components[binary] = {
            "type": "file",
            "name": binary,
            "bom-ref": binary,
            "version": version,
            "hashes": [{"alg": "SHA-256", "content": digest}],
        }
        edges[root].add(binary)
    packages = {"mbrc_core.dll": "mbrc-core", "mbrc-helper.exe": "mbrc-helper"}
    inventories = {
        binary: add_rust(components, edges, binary, package)
        for binary, package in packages.items()
    }
    for binary, expected in inventories.items():
        differences = reachable(edges, binary) ^ expected
        if differences:
            raise ValueError(f"Cargo inventory mismatch for {binary}: {differences}")
    edges["mbrc_core.dll"].add(web_app["bom-ref"])
    add_managed(components, edges)
    bom["components"] = list(components.values())
    bom["dependencies"] = [
        {"ref": ref, "dependsOn": sorted(edges[ref])} for ref in [root, *components]
    ]
    validate(bom)
    output = dist / f"musicbee_remote_{version}.cdx.json"
    output.write_text(json.dumps(bom, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    generate(sys.argv[1], Path("build/web.cdx.json"), Path("build/dist"))
