# RedCast - AMD fork of NV Broadcast
# Licensed under GPL-3.0-or-later - see LICENSE file
#
"""Errors and value validation for API v1.

Ranges and enums come from ``paths.json``, which the Rust crate ``redcast-proto`` generates from its
single table of settable paths (Appendix B of docs/rust/API.md). Nothing is retyped here.
"""

from __future__ import annotations

import json
import math
from pathlib import Path

MAX_STR_BYTES = 4096

ERROR_CODES = (
    "unauthorized", "invalid_params", "invalid_value", "unsupported", "busy",
    "unavailable", "not_ready", "camera_error", "internal",
)


class ApiError(Exception):
    """An error that is sent to the client as ``{"code", "message", "data"?}``."""

    def __init__(self, code: str, message: str, data=None):
        super().__init__(f"{code}: {message}")
        assert code in ERROR_CODES, code
        self.code = code
        self.message = message
        self.data = data

    def to_json(self) -> dict:
        out = {"code": self.code, "message": self.message}
        if self.data is not None:
            out["data"] = self.data
        return out


def _load_table() -> dict[str, dict]:
    rows = json.loads(Path(__file__).with_name("paths.json").read_text(encoding="utf-8"))
    return {row["path"]: row for row in rows}


_TABLE = _load_table()


def settable_paths() -> list[str]:
    return list(_TABLE)


def spec(path: str) -> dict | None:
    return _TABLE.get(path)


def is_resolution_path(path: str) -> bool:
    return path in ("/video/width", "/video/height")


def validate(path: str, value):
    """Return ``value`` as it will be stored, or raise ``ApiError`` (never clamps)."""
    s = _TABLE.get(path)
    if s is None:
        raise ApiError("invalid_params", f"{path} is not a settable path")

    def bad(what: str) -> ApiError:
        return ApiError("invalid_value", f"{path}: {what}")

    kind = s["type"]
    if kind == "bool":
        if isinstance(value, bool):
            return value
        raise bad("expected true or false")
    if kind in ("int", "float"):
        if isinstance(value, bool) or not isinstance(value, (int, float)):
            raise bad("expected a whole number" if kind == "int" else "expected a number")
        if kind == "int":
            if isinstance(value, float):
                if not value.is_integer() or abs(value) >= 9.0e15:
                    raise bad("expected a whole number")
                value = int(value)
        else:
            value = float(value)
            if not math.isfinite(value):
                raise bad("must be finite")
        if value < s["min"] or value > s["max"]:
            raise bad(f"must be {s['min']}-{s['max']}")
        return value
    if kind == "enum":
        if isinstance(value, str) and value in s["values"]:
            return value
        raise bad("must be one of " + ", ".join(s["values"]))
    if kind == "string":
        if not isinstance(value, str):
            raise bad("expected a string")
        if len(value.encode("utf-8")) > MAX_STR_BYTES:
            raise bad(f"longer than {MAX_STR_BYTES} bytes")
        return value
    raise ApiError("internal", f"{path}: unknown type {kind}")
