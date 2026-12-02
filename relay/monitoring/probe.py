#!/usr/bin/env python3
import argparse
import contextlib
import http.client
import json
import os
import re
import ssl
import stat
import sys
import time
from urllib.parse import urlsplit


class ProbeFailure(Exception):
    pass


def load_config(path):
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as source:
        info = os.fstat(source.fileno())
        if not stat.S_ISREG(info.st_mode) or info.st_uid != os.geteuid() or info.st_mode & 0o077:
            raise ValueError("expected a private file owned by the probe user")
        raw = source.read(4097)
    if len(raw) > 4096:
        raise ValueError("configuration is too large")
    config = json.loads(raw)
    if not isinstance(config, dict):
        raise ValueError("invalid configuration")

    origin = urlsplit(config.get("origin", ""))
    if (origin.scheme != "https" or not origin.hostname or origin.username is not None
            or origin.path not in ("", "/") or origin.query or origin.fragment):
        raise ValueError("expected an HTTPS origin")
    device = config.get("device_id", "")
    token = config.get("session_token", "")
    cookie = config.get("device_cookie", "")
    if (not re.fullmatch(r"[a-f0-9]{32}", device)
            or not re.fullmatch(r"[A-Za-z0-9._~-]{1,512}", token)
            or not re.fullmatch(r"[A-Za-z0-9._~-]{1,512}", cookie)):
        raise ValueError("invalid device or credential format")
    return origin.hostname, origin.port, device, {
        "Authorization": "Bearer " + token,
        "Cookie": "naro_device_v2=" + cookie,
    }


def get_json(host, port, path, headers):
    # HTTPSConnection verifies TLS by default and never follows a redirect.
    with contextlib.closing(http.client.HTTPSConnection(host, port, timeout=8)) as connection:
        connection.request("GET", path, headers=headers)
        response = connection.getresponse()
        if response.status != 200:
            raise ProbeFailure(f"http_{response.status}")
        body = response.read(32769)
    if len(body) > 32768:
        raise ProbeFailure("response_too_large")
    try:
        result = json.loads(body)
    except (ValueError, UnicodeError):
        raise ProbeFailure("invalid_response") from None
    if not isinstance(result, dict):
        raise ProbeFailure("invalid_response")
    return result


def main():
    parser = argparse.ArgumentParser(description="Check a paired Naro relay-to-desktop connection.")
    parser.add_argument("config", help="path to an owner-only JSON configuration file")
    args = parser.parse_args()
    try:
        host, port, device, auth = load_config(args.config)
    except (OSError, TypeError, ValueError, AttributeError):
        print("FAIL phase=config reason=missing_or_invalid_private_file", file=sys.stderr)
        return 2

    device_api = f"/devices/{device}/api"
    phases = (
        ("relay_health", "/healthz", {}),
        ("paired_access", f"{device_api}/access", auth),
        ("desktop_activity", f"{device_api}/activity", auth),
    )
    elapsed = []
    for phase, path, headers in phases:
        start = time.monotonic()
        try:
            result = get_json(host, port, path, headers)
            if phase == "relay_health" and result.get("status") != "ok":
                raise ProbeFailure("invalid_health_response")
            if phase == "paired_access":
                if result.get("authenticated") is not True or result.get("paired") is not True:
                    raise ProbeFailure("not_paired")
                if result.get("online") is not True:
                    raise ProbeFailure("desktop_offline")
            if phase == "desktop_activity" and not (
                isinstance(result.get("running"), list) and isinstance(result.get("finished"), list)
            ):
                raise ProbeFailure("invalid_activity_response")
        except ProbeFailure as error:
            reason = str(error)
        except ssl.SSLError:
            reason = "tls_error"
        except TimeoutError:
            reason = "timeout"
        except (OSError, http.client.HTTPException, ValueError):
            reason = "transport_error"
        else:
            elapsed.append(f"{phase}_ms={(time.monotonic() - start) * 1000:.0f}")
            continue
        print(f"FAIL phase={phase} reason={reason}", file=sys.stderr)
        return 1
    print("OK " + " ".join(elapsed))
    return 0


if __name__ == "__main__":
    sys.exit(main())
