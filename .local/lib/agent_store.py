"""agent_store - the one place Python gets the path of a ~/.agent store.

The Python side of .local/lib/agent-store.sh (store_dir) and agent-core's `store` module: the
registry .config/agent-stores/stores.json names every store and the file that writes it, and this
resolves a name against it, so a store nobody registered has no path, and a write path goes only to
that writer. How to add a store: ARCHITECTURE.md, "Stores".

    root()                        the store: $AGENT_STORE_DIR, else ~/.agent
    store_under(home, name)       <home>/.agent/<name>, for a caller holding a home other than this
                                  process's (agent-core's `store::under`); reads no $AGENT_STORE_DIR
    store_dir(name, write=False)  <root>/<name>; StoreError for a name the registry lacks, or for
                                  write=True from a file the store does not name as its writer
    load_json(path)               the parsed JSON file (a str or Path), None when it is missing, unreadable
                                  or not JSON: the read of a snapshot or a record in a store

The writer is the file whose code calls store_dir, matched by its path inside its repo, as in the
shell helper: `private:<path>` names one in the private overlay, and `skill:<name>` no script.
"""
import json
import os
import sys

_LIB = os.path.dirname(os.path.realpath(__file__))


class StoreError(Exception):
    pass


def registry_path():
    """$AGENT_STORES_REGISTRY (tests), else the one in the repo this file sits in."""
    return os.environ.get("AGENT_STORES_REGISTRY") or os.path.join(_LIB, "..", "..", ".config", "agent-stores", "stores.json")


def root():
    return os.environ.get("AGENT_STORE_DIR") or os.path.join(os.path.expanduser("~"), ".agent")


def store_under(home, name):
    """The store `name` under a given home: a scratch or copied tree names its own home, and
    $AGENT_STORE_DIR belongs to this process, so it is not read."""
    _writers(name)
    return os.path.join(str(home), ".agent", name)


def _writers(name):
    reg = registry_path()
    try:
        with open(reg) as f:
            stores = json.load(f).get("stores") or {}
    except (OSError, ValueError) as e:
        raise StoreError(f"cannot read the registry {reg}: {e}") from None
    if name not in stores:
        raise StoreError(f"no store '{name}' in {reg}: add it there first (ARCHITECTURE.md, Stores)")
    e = stores[name]
    if not isinstance(e, dict):
        raise StoreError(f"store '{name}' in {reg} is not an object: give it a writer and a holds line")
    ws = e.get("writers") if isinstance(e.get("writers"), list) else [e.get("writer")]
    return [w for w in ws if isinstance(w, str)]


def store_dir(name, write=False):
    ws = _writers(name)
    if write:
        caller = os.path.realpath(sys._getframe(1).f_code.co_filename)
        mine = [w.removeprefix("private:") for w in ws if not w.startswith("skill:")]
        if not any(caller.endswith("/" + w) for w in mine):
            raise StoreError(f"{caller} does not write '{name}'; its writer is {','.join(ws) or 'none'} ({registry_path()})")
    return os.path.join(root(), name)


def load_json(path):
    try:
        with open(path) as f:
            return json.load(f)
    except (OSError, ValueError, TypeError):
        return None
