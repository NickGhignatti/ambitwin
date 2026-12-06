"""LD-4 (QA-P-01): p99 from ingest accepted to socket event is under 1 s.

Timed at this test's own socket client: socket does not time the path itself.
"""

import time
from concurrent.futures import ThreadPoolExecutor

import httpx

from support import telemetry
from support.claims import gateway_claims_headers
from support.config import SOCKET_URL
from support.dashboard_socket import DashboardSocket
from support.percentiles import MIN_SAMPLES_FOR_P99, p99


def _one_round_trip(index: int) -> float:
    building_id, room_id = telemetry.new_room()
    headers = gateway_claims_headers()

    with httpx.Client(timeout=10.0) as client:
        telemetry.register_dashboard_preference(client, building_id)

        dashboard = DashboardSocket(building_id)
        dashboard.connect(SOCKET_URL, headers=headers)
        try:
            start = time.monotonic()
            response = telemetry.ingest_temperature(client, building_id, room_id, value=float(index))
            assert response.status_code == 202

            dashboard.wait_for_telemetry(timeout=10.0)
            return time.monotonic() - start
        finally:
            dashboard.disconnect()


def test_ingestion_to_socket_p99_is_under_one_second():
    with ThreadPoolExecutor(max_workers=20) as pool:
        latencies = list(pool.map(_one_round_trip, range(MIN_SAMPLES_FOR_P99)))

    observed = p99(latencies)

    # the assert says pass or fail, never how much room is left
    print(
        f"\n[#340 baseline] ingestion-to-dashboard p99:  {observed * 1000:.0f}ms"
        f"\n[#340 baseline] ingestion-to-dashboard mean: "
        f"{sum(latencies) / len(latencies) * 1000:.0f}ms"
    )

    assert observed <= 1.0, (
        f"p99 ingestion-to-leaving-socket latency {observed:.3f}s exceeded 1s"
    )
