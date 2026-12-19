# RedCast - AMD fork of NV Broadcast
# Licensed under GPL-3.0-or-later - see LICENSE file
#
"""RFC 6902 subset used by ``state.patch``: ``add``, ``replace``, ``remove`` (same rules as redcast-proto)."""

from __future__ import annotations


def _escape(token: str) -> str:
    return token.replace("~", "~0").replace("/", "~1")


def diff(old, new, path: str = "") -> list[dict]:
    """Operations that turn ``old`` into ``new``: objects key by key, anything else (arrays too) as one replace."""
    out: list[dict] = []
    _diff_into(old, new, path, out)
    return out


def _diff_into(old, new, path: str, out: list[dict]) -> None:
    if isinstance(old, dict) and isinstance(new, dict):
        for key in old:
            if key not in new:
                out.append({"op": "remove", "path": f"{path}/{_escape(key)}"})
        for key, value in new.items():
            sub = f"{path}/{_escape(key)}"
            if key not in old:
                out.append({"op": "add", "path": sub, "value": value})
            else:
                _diff_into(old[key], value, sub, out)
    elif old != new or type(old) is not type(new):
        # 1 and 1.0 compare equal in Python but are different JSON numbers for the Rust side
        out.append({"op": "replace", "path": path, "value": new})


def pointer_get(doc, path: str, default=None):
    """Value at a JSON pointer, or ``default``."""
    cur = doc
    if path == "":
        return cur
    for token in path[1:].split("/"):
        token = token.replace("~1", "/").replace("~0", "~")
        if isinstance(cur, dict) and token in cur:
            cur = cur[token]
        elif isinstance(cur, list) and token.isdigit() and int(token) < len(cur):
            cur = cur[int(token)]
        else:
            return default
    return cur
