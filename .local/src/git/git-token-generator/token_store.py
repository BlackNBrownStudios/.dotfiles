"""Where git-token-generator keeps its tokens and how it encrypts them: the one home of the config
paths and the key for git_token_generator.py, view_tokens.py and delete_tokens.py.

The stored form is {platform: [entry]}, each entry's "token" Fernet-encrypted with KEY_FILE."""

import json
import os
import tempfile
from pathlib import Path

from cryptography.fernet import Fernet

CONFIG_DIR = Path.home() / ".config" / "git-token-generator"
TOKENS_FILE = CONFIG_DIR / "tokens.json"
KEY_FILE = CONFIG_DIR / "key.key"


def _write_private(path, data, replace=True):
    """Write data to path whole, readable by its owner only from the first byte: a temp file in
    CONFIG_DIR, then renamed over path, or with replace=False linked to it, which fails with
    FileExistsError when path exists."""
    CONFIG_DIR.mkdir(mode=0o700, parents=True, exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=CONFIG_DIR)
    try:
        with os.fdopen(fd, "wb") as f:
            f.write(data)
            f.flush()
            os.fsync(f.fileno())
        if replace:
            os.replace(tmp, path)
        else:
            os.link(tmp, path)
    finally:
        if os.path.exists(tmp):
            os.unlink(tmp)


def cipher(create=False):
    """The Fernet cipher over KEY_FILE; with no key, a new one when create is set, else None.
    Two first runs at once end on the same key: the one that loses the link reads the winner's."""
    if not KEY_FILE.exists():
        if not create:
            return None
        try:
            _write_private(KEY_FILE, Fernet.generate_key(), replace=False)
        except FileExistsError:
            pass
    return Fernet(KEY_FILE.read_bytes())


def load_stored():
    """The stored tokens, still encrypted, or None when there is no tokens file."""
    if not TOKENS_FILE.exists():
        return None
    with open(TOKENS_FILE, "r") as f:
        return json.load(f)


def save_stored(stored):
    """Write the stored form (tokens encrypted) to TOKENS_FILE."""
    _write_private(TOKENS_FILE, json.dumps(stored, indent=2).encode())


def encrypt(fernet, token):
    return fernet.encrypt(token.encode()).decode()


def decrypt(fernet, stored, on_error=None):
    """A copy of stored with each token decrypted. An entry that fails raises, or with on_error is
    passed to it, with the exception, and left out."""
    out = {}
    for platform, entries in stored.items():
        out[platform] = []
        for entry in entries:
            try:
                plain = fernet.decrypt(entry["token"].encode()).decode()
            except Exception as e:
                if on_error is None:
                    raise
                on_error(entry, e)
                continue
            out[platform].append({**entry, "token": plain})
    return out
