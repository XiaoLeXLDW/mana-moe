"""Refresh the Rust inventory and non-Apache notices from locked Cargo sources."""
import json
import subprocess
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TARGETS = [
    ("mana-moe", "x86_64-pc-windows-gnullvm", "桌面端"),
    ("mana-moe-relay", "x86_64-unknown-linux-musl", "中继"),
]


def cargo(*args):
    return subprocess.check_output(["cargo", *args, "--locked"], cwd=ROOT / "server").decode()


def texts(package):
    root = Path(package["manifest_path"]).parent
    name = package["name"]
    license_id = package["license"]
    # These crates omit the repository-level MIT license. Recheck both the
    # bindings and the bundled Microsoft SDK notices when upgrading them.
    if name in ("webview2-com", "webview2-com-sys") and package["version"] == "0.39.1":
        for filename in ("webview2-rs.txt", "Microsoft.Web.WebView2-LICENSE.txt",
                         "Microsoft.Web.WebView2-NOTICE.txt"):
            if not (ROOT / "licenses" / filename).is_file():
                raise ValueError(f"Missing WebView2 license file: {filename}")
        return
    if name == "qrcodegen":
        yield (root / "src/lib.rs").read_text("utf-8").split("*/", 1)[0] + "*/"
        return
    if name == "ring":
        paths = ["LICENSE", "LICENSE-other-bits", "LICENSE-BoringSSL", "src/polyfill/once_cell/LICENSE-MIT"]
    elif name == "unicode-ident":
        paths = ["LICENSE-UNICODE"]
    elif "Apache-2.0" in license_id and " AND " not in license_id:
        # The shared Apache text is distributed separately.
        paths = []
    else:
        paths = sorted(p.name for p in root.glob("LICENSE*") if p.is_file())
        if not paths:
            raise ValueError(f"Review license for {name}")
    for path in paths + sorted(p.name for p in root.glob("NOTICE*") if p.is_file()):
        yield (root / path).read_text("utf-8")


def main():
    packages = {}
    targets = defaultdict(list)
    for binary, target, label in TARGETS:
        metadata = json.loads(cargo("metadata", "--format-version", "1", "--filter-platform", target))
        for package in metadata["packages"]:
            packages[package["name"], package["version"]] = package
        tree = cargo("tree", "-p", binary, "--target", target, "-e", "normal,no-proc-macro",
                     "--prefix", "none", "--format", "{p}")
        for line in sorted(set(tree.splitlines())):
            name, version, *_ = line.split()
            key = (name, version.removeprefix("v"))
            if packages[key]["source"] and label not in targets[key]:
                targets[key].append(label)

    notices = ROOT / "THIRD_PARTY_NOTICES.md"
    marker = "<!-- cargo -->"
    intro, found, _ = notices.read_text("utf-8").partition(marker)
    if not found:
        raise ValueError(f"Missing {marker}")
    table = [intro + marker, "", "| crate | 版本 | 目标 | 上游许可 |", "|---|---|---|---|"]
    licenses = defaultdict(list)
    for name, version in sorted(targets):
        pkg = packages[name, version]
        labels = "、".join(targets[name, version])
        url = f"https://crates.io/crates/{name}/{version}"
        table.append(f"| [{name}]({url}) | {version} | {labels} | {pkg['license']} |")
        for text in texts(pkg):
            body = "\n".join(line.rstrip() for line in text.strip().splitlines())
            licenses[body.replace("@", " [at] ")].append(f"{name} {version}")

    sections = [", ".join(names) + "\n\n" + body for body, names in licenses.items()]
    (ROOT / "licenses/Rust.txt").write_bytes(("\n\n" + "-" * 72 + "\n\n").join(sections).encode() + b"\n")
    notices.write_bytes(("\n".join(table) + "\n").encode())
    print(f"{len(targets)} third-party packages, {len(licenses)} license sections")


if __name__ == "__main__":
    main()
