#!/usr/bin/env python3
"""Pin every ghcr.io `:latest` image in the manifests on stdin to the digest it points at now.

A node keeps the `:latest` it already pulled, so a new image would never start. A digest
changes the pod spec, so applying the output rolls exactly the services that changed.
"""

import functools
import json
import re
import sys
import urllib.request

LATEST_IMAGE = re.compile(r"(?<=image: )ghcr\.io/([^\s:@]+):latest$", re.MULTILINE)
# without these the registry answers with one CPU's manifest instead of the multi-arch index
MANIFEST_TYPES = ", ".join(
    [
        "application/vnd.oci.image.index.v1+json",
        "application/vnd.oci.image.manifest.v1+json",
        "application/vnd.docker.distribution.manifest.list.v2+json",
        "application/vnd.docker.distribution.manifest.v2+json",
    ]
)
TIMEOUT_SECONDS = 30


def pin_images(manifests, resolve_digest):
    """Return the manifests with each `ghcr.io/<repository>:latest` replaced by its digest."""
    resolve_once = functools.cache(resolve_digest)
    return LATEST_IMAGE.sub(lambda image: f"ghcr.io/{image[1]}@{resolve_once(image[1])}", manifests)


def ghcr_digest(repository):
    """Ask ghcr.io which digest `latest` points at. Public packages only: no login."""
    token_url = f"https://ghcr.io/token?scope=repository:{repository}:pull"
    with urllib.request.urlopen(token_url, timeout=TIMEOUT_SECONDS) as response:
        token = json.load(response)["token"]
    request = urllib.request.Request(
        f"https://ghcr.io/v2/{repository}/manifests/latest",
        headers={"Authorization": f"Bearer {token}", "Accept": MANIFEST_TYPES},
        method="HEAD",
    )
    with urllib.request.urlopen(request, timeout=TIMEOUT_SECONDS) as response:
        return response.headers["Docker-Content-Digest"]


if __name__ == "__main__":
    # written only once every image resolved: a failure hands kubectl nothing to apply
    sys.stdout.write(pin_images(sys.stdin.read(), ghcr_digest))
