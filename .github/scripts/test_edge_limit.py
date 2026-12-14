#!/usr/bin/env python3
"""Self-check for the gateway's limited paths. Run: python3 .github/scripts/test_edge_limit.py"""

import re
from pathlib import Path

manifest = (Path(__file__).resolve().parents[2] / "infra/k8s/istio-rate-limit.yml").read_text()
limited_paths = [re.compile(pattern) for pattern in re.findall(r'regex: "(.+?)"', manifest)]


def is_limited(path):
    return any(pattern.match(path) for pattern in limited_paths)


def test_sign_in_and_sign_up_are_limited():
    for path in ["/gateway/login", "/gateway/register", "/gateway/login?next=1", "/gateway/login/"]:
        assert is_limited(path), path


def test_session_renewal_is_not_limited():
    assert not is_limited("/gateway/refresh")


if __name__ == "__main__":
    test_sign_in_and_sign_up_are_limited()
    test_session_renewal_is_not_limited()
    print("ok")
