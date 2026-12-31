"""Collect notices for normal dependencies from locked, platform-filtered Cargo metadata."""
import json
import sys
from pathlib import Path


def runtime_packages(metadata):
    graph = metadata["resolve"]
    nodes = {node["id"]: node for node in graph["nodes"]}
    pending = [graph["root"]]
    visited = set()
    while pending:
        key = pending.pop()
        if key in visited:
            continue
        visited.add(key)
        for dep in nodes[key]["deps"]:
            if any(kind["kind"] is None for kind in dep["dep_kinds"]):
                pending.append(dep["pkg"])
    return [p for p in metadata["packages"] if p["id"] in visited and p["source"]]


def license_files(package, roots):
    name = package["name"]
    root = Path(package["manifest_path"]).parent
    prefixes = ("license", "licence", "copying", "unlicense", "notice")
    files = sorted(p for p in root.iterdir() if p.is_file() and p.name.lower().startswith(prefixes))
    if package["license_file"]:
        files.append(root / package["license_file"])
    # Some workspace crates ship their license only in the parent project.
    if not files:
        if name.startswith("quickjs-jit-"):
            files.append(roots["quickjs-jit"] / "LICENSE")
        elif name.startswith("rust-i18n-"):
            files.append(roots["rust-i18n"] / "LICENSE")
        elif name == "alloc-stdlib":
            files.append(roots["alloc-no-stdlib"] / "LICENSE")
        elif "Apache-2.0" in (package["license"] or "").split("/"):
            files.append(roots["anyhow"] / "LICENSE-APACHE")
        else:
            project = "simd" if name in {"base64-simd", "hex-simd", "vsimd"} else name
            files.append(Path("packaging/licenses") / f"{project}.license")
    if name == "quickjs-jit-sys":
        files.extend([root / "quickjs/LICENSE", root / "vendor/wasi-libc/NOTICE.md"])
    if name == "nsh-js":
        files.append(root / "third_party/llrt-types/LICENSE")
    return files


def main():
    packages = runtime_packages(json.load(sys.stdin))
    roots = {p["name"]: Path(p["manifest_path"]).parent for p in packages}
    texts = {}
    missing = []
    print("NuxShot third-party licenses and notices\n")
    for package in packages:
        references = []
        for path in license_files(package, roots):
            if not path.is_file():
                missing.append((package["name"], str(path)))
                continue
            body = path.read_text(encoding="utf-8").strip()
            if not body:
                raise ValueError(f"Empty license: {path}")
            index = texts.setdefault(body, len(texts) + 1)
            references.append(f"[{index}]")
        marker = "[SPDX-only: license text not shipped]" if not references else ""
        print(package["name"], package["version"], package["license"] or "", *references, marker)
    for body, index in texts.items():
        print(f"\n[{index}]\n{body}")
    if missing:
        print("\nLicense files not shipped by dependency packages", file=sys.stderr)
        for package, path in missing:
            print(f"- {package}: {path}", file=sys.stderr)
        raise SystemExit(
            "Add a verified license text under packaging/licenses or provide a package license_file"
        )


if __name__ == "__main__":
    main()
