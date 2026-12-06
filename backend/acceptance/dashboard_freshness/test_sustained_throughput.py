"""LD-4: 50 readings/s for 12 s are all accepted and all reach an open dashboard.

Asserts loss, not speed: a rate floor would fail on a slow CI machine. Numbers are printed.
"""

import time
from concurrent.futures import ThreadPoolExecutor

import httpx

from support import telemetry
from support.claims import gateway_claims_headers
from support.config import SOCKET_URL
from support.dashboard_socket import DashboardSocket
from support.percentiles import MIN_SAMPLES_FOR_P99, p99

TARGET_RATE_HZ = 50
DURATION_SECONDS = 12
TOTAL_READINGS = TARGET_RATE_HZ * DURATION_SECONDS
ROOMS = 10
# the pacer limits the rate, not the pool: 20 threads saturate only past 400 ms a POST
WORKERS = 20
DRAIN_IDLE_SECONDS = 5.0

assert TOTAL_READINGS >= MIN_SAMPLES_FOR_P99


def _paced_ingest(
    client: httpx.Client,
    building_id: str,
    room_ids: list[str],
    start: float,
    index: int,
) -> tuple[int, float]:
    """Post reading `index` at its scheduled slot, returning (status, seconds)."""
    scheduled = start + index / TARGET_RATE_HZ
    delay = scheduled - time.monotonic()
    if delay > 0:
        time.sleep(delay)

    sent_at = time.monotonic()
    response = telemetry.ingest_temperature(
        client,
        building_id,
        room_ids[index % ROOMS],
        value=float(20 + index % 5),
    )
    return response.status_code, time.monotonic() - sent_at


def test_sustained_ingest_is_accepted_and_delivered_without_loss():
    building_id, _ = telemetry.new_room()
    room_ids = [telemetry.new_room()[1] for _ in range(ROOMS)]

    with httpx.Client(timeout=30.0) as client:
        telemetry.register_dashboard_preference(client, building_id)

        dashboard = DashboardSocket(building_id)
        dashboard.connect(SOCKET_URL, headers=gateway_claims_headers())
        try:
            start = time.monotonic()
            with ThreadPoolExecutor(max_workers=WORKERS) as pool:
                results = list(
                    pool.map(
                        lambda index: _paced_ingest(client, building_id, room_ids, start, index),
                        range(TOTAL_READINGS),
                    )
                )
            elapsed = time.monotonic() - start
            delivered = dashboard.drain_telemetry(idle_timeout=DRAIN_IDLE_SECONDS)
        finally:
            dashboard.disconnect()

    statuses = [status for status, _ in results]
    latencies = [seconds for _, seconds in results]
    accepted = sum(1 for status in statuses if status == 202)

    print(
        f"\n[#340 baseline] offered {TARGET_RATE_HZ}/s over {TOTAL_READINGS} readings"
        f"\n[#340 baseline] achieved accept rate: {accepted / elapsed:.1f}/s ({elapsed:.1f}s)"
        f"\n[#340 baseline] ingest latency p99:   {p99(latencies) * 1000:.0f}ms"
        f"\n[#340 baseline] ingest latency mean:  {sum(latencies) / len(latencies) * 1000:.0f}ms"
        f"\n[#340 baseline] delivered/sent:       {delivered}/{accepted}"
    )

    rejected = sorted({status for status in statuses if status != 202})
    assert accepted == TOTAL_READINGS, (
        f"{TOTAL_READINGS - accepted} of {TOTAL_READINGS} readings were not accepted "
        f"at {TARGET_RATE_HZ}/s (statuses seen: {rejected})"
    )
    assert delivered == accepted, (
        f"{accepted - delivered} of {accepted} accepted readings never reached the "
        f"dashboard at {TARGET_RATE_HZ}/s — the pipeline drops telemetry under load"
    )
