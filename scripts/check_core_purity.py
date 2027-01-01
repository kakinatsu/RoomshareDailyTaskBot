"""Check that the pure crates do not depend on serialization, Worker or I/O crates.

From the repository root:
    python scripts/check_core_purity.py
    python -m unittest discover -s scripts -p test_check_core_purity.py

The pure crates (crates/domain, crates/application, crates/dialogue) hold business
rules, calculations and the Discord dialogue steps only. JSON and Discord/D1 belong to persistence, presentation and
worker, so a normal or build dependency on any crate below, direct or
indirect, fails.
Optional dependencies count too: dependencies are resolved with every feature on.
The list names the families this project could plausibly pull in; it is not
a complete catalogue of every I/O crate.

Each pure crate is resolved on its own (`cargo tree -p`), for every target.
`cargo metadata` would merge the features of the whole workspace: the
persistence crate turns on chrono's `wasmbind` feature through `worker`, and
that would show up as chrono -> js-sys under the pure crates although they do
not ask for it.
"""

from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
PURE = ("roomshare-domain", "roomshare-application", "roomshare-dialogue")
FORBIDDEN_PREFIXES = (
    # serialization
    "serde", "bincode", "postcard", "ciborium", "prost", "rmp",
    # Cloudflare Worker and the browser/JS bridge
    "worker", "wasm-bindgen", "js-sys", "web-sys",
    # network, async runtime, randomness
    "reqwest", "hyper", "tokio", "getrandom", "rand",
)


def forbidden(name):
    return any(name == p or name.startswith(p + "-") or name.startswith(p + "_") for p in FORBIDDEN_PREFIXES)


def violations(metadata):
    """Yield (pure crate, path of package names to a forbidden crate)."""
    packages = {p["id"]: p["name"] for p in metadata["packages"]}
    nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
    for root in (i for i, name in packages.items() if name in PURE):
        seen = {root}
        stack = [(root, [packages[root]])]
        while stack:
            current, path = stack.pop()
            for dep in nodes[current]["deps"]:
                # Dev-dependencies are only for tests; build and normal ones ship.
                kinds = [kind["kind"] for kind in dep["dep_kinds"]]
                if kinds and all(kind == "dev" for kind in kinds):
                    continue
                name = packages[dep["pkg"]]
                if forbidden(name):
                    yield packages[root], path + [name]
                elif dep["pkg"] not in seen:
                    seen.add(dep["pkg"])
                    stack.append((dep["pkg"], path + [name]))


LINE = re.compile(r"^(\d+)(\S+) v(\S+)")


def tree_metadata(output):
    """Turn `cargo tree --prefix depth -f "{p}"` output into the shape of `cargo metadata`.

    Every edge is a normal one: the tree is asked for normal and build dependencies only.
    """
    packages, deps, stack = {}, {}, []
    for line in output.splitlines():
        match = LINE.match(line)
        if not match:
            continue
        depth, name, version = int(match[1]), match[2], match[3]
        node = f"{name} {version}"
        packages[node] = name
        deps.setdefault(node, [])
        del stack[depth:]
        if stack and node not in deps[stack[-1]]:
            deps[stack[-1]].append(node)
        stack.append(node)
    return {
        "packages": [{"id": i, "name": n} for i, n in packages.items()],
        "resolve": {
            "nodes": [
                {"id": i, "deps": [{"pkg": d, "dep_kinds": [{"kind": None}]} for d in ds]}
                for i, ds in deps.items()
            ]
        },
    }


def resolve(crate):
    output = subprocess.check_output(
        [
            "cargo", "tree", "--locked", "-p", crate, "-e", "normal,build",
            "--target", "all", "--all-features", "--prefix", "depth", "-f", "{p}",
        ],
        cwd=ROOT,
        text=True,
    )
    return tree_metadata(output)


def main():
    found = []
    for crate in PURE:
        try:
            metadata = resolve(crate)
        except subprocess.CalledProcessError:
            # cargo has already printed why (no such package, an outdated Cargo.lock, ...).
            print(f"error: could not resolve the dependencies of {crate}")
            return 1
        found.extend(v for v in violations(metadata) if v[0] == crate)
    for crate, path in found:
        print(f"error: {crate} depends on {path[-1]} ({' -> '.join(path)})")
    if found:
        return 1
    print("Pure crates check passed (" + ", ".join(PURE) + ").")
    return 0


if __name__ == "__main__":
    sys.exit(main())
