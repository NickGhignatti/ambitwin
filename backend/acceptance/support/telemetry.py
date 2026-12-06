import hashlib
import hmac
import json
import time
import uuid

import httpx

from support import config
from support.claims import gateway_claims_headers

# a full endpoint, not a base: edge tests also aim at /ingest/batch
INGEST_URL = f"{config.TELEMETRY_URL}/ingest"


def new_room() -> tuple[str, str]:
    """A fresh (building, room) id pair, so tests never share data."""
    return f"bldg-{uuid.uuid4().hex[:12]}", f"room-{uuid.uuid4().hex[:8]}"


def register_dashboard_preference(client: httpx.Client, building_id: str) -> None:
    """Gives the building a dashboard preference row; needed before any ingest.

    dashboard drops ticks for a building with no row, so the test would time out, not fail.
    """
    response = client.post(
        f"{config.DASHBOARD_URL}/preferences/init/{building_id}",
        headers=gateway_claims_headers(),
    )
    response.raise_for_status()


def ingest_temperature(
    client: httpx.Client,
    building_id: str,
    room_id: str,
    value: float,
    timestamp_ms: int | None = None,
    ingest_url: str = INGEST_URL,
) -> httpx.Response:
    body = {
        "buildingId": building_id,
        "readings": [
            {
                "type": "temperature",
                "roomId": room_id,
                "timestamp": timestamp_ms
                if timestamp_ms is not None
                else int(time.time() * 1000),
                "value": value,
            }
        ],
    }
    return post_reading(client, body, ingest_url)


def post_reading(
    client: httpx.Client, body: dict, ingest_url: str = INGEST_URL
) -> httpx.Response:
    """Signed exactly like a real gateway: HMAC-SHA256 over the bytes on the wire,
    so the body is serialised here rather than by httpx's json= encoder.
    """
    raw = json.dumps(body, separators=(",", ":")).encode()
    signature = hmac.new(
        config.TELEMETRY_INGEST_SECRET.encode(), raw, hashlib.sha256
    ).hexdigest()
    return client.post(
        ingest_url,
        content=raw,
        headers={"content-type": "application/json", "x-signature": signature},
    )


def latest(client: httpx.Client, metric: str, building_id: str, room_id: str) -> dict:
    """Stored payload for one metric in one room. The route is generic over the plugin
    registry, so `metric` is whatever key a plugin registered.
    """
    response = client.get(
        f"{config.TELEMETRY_URL}/{metric}/latest",
        params={"building": building_id, "roomId": room_id},
        headers=gateway_claims_headers(),
    )
    response.raise_for_status()
    return response.json()["data"]


def read_collector(client: httpx.Client, url: str, *, signed: bool = True) -> httpx.Response:
    """GET the collector's router list, signed as ap-collector signs it."""
    if not signed:
        return client.get(url)
    stamp = str(int(time.time()))
    signature = hmac.new(
        config.TELEMETRY_INGEST_SECRET.encode(), f"GET /collector\n\n{stamp}".encode(), hashlib.sha256
    ).hexdigest()
    return client.get(url, headers={"X-Signature": signature, "X-Timestamp": stamp})
