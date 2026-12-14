#!/usr/bin/env python3
"""Self-check for scripts/ops/pin-images.py. Run directly: python3 .github/scripts/test_pin_images.py"""

import importlib.util
from pathlib import Path

spec = importlib.util.spec_from_file_location(
    "pin_images", Path(__file__).resolve().parents[2] / "scripts/ops/pin-images.py"
)
pin_images = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pin_images)


def test_only_our_latest_images_are_pinned():
    manifests = """\
          image: ghcr.io/owner/app-twin:latest
          image: ghcr.io/owner/app-twin:latest
          image: ghcr.io/owner/app-socket:v1
          image: redis:8.10.1-alpine
"""
    resolved = []

    def resolve_digest(repository):
        resolved.append(repository)
        return "sha256:abc"

    assert pin_images.pin_images(manifests, resolve_digest) == """\
          image: ghcr.io/owner/app-twin@sha256:abc
          image: ghcr.io/owner/app-twin@sha256:abc
          image: ghcr.io/owner/app-socket:v1
          image: redis:8.10.1-alpine
"""
    assert resolved == ["owner/app-twin"]


if __name__ == "__main__":
    test_only_our_latest_images_are_pinned()
    print("ok")
