"""LD-4: a reading ingested while the socket is down is readable over REST after reconnecting.

Proves the value is there to re-fetch; whether the UI re-renders is a browser test.
"""

import httpx

from support import telemetry
from support.claims import gateway_claims_headers
from support.config import SOCKET_URL
from support.dashboard_socket import DashboardSocket


def test_reading_ingested_during_an_outage_is_available_after_reconnecting():
    building_id, room_id = telemetry.new_room()
    headers = gateway_claims_headers()

    with httpx.Client(timeout=10.0) as client:
        telemetry.register_dashboard_preference(client, building_id)

        dashboard = DashboardSocket(building_id)
        dashboard.connect(SOCKET_URL, headers=headers)

        # a known older value, so the final assert proves the new reading won
        pre_outage = telemetry.ingest_temperature(client, building_id, room_id, value=20.0)
        assert pre_outage.status_code == 202
        dashboard.wait_for_telemetry(timeout=10.0)

        dashboard.disconnect()

        during_outage = telemetry.ingest_temperature(client, building_id, room_id, value=30.0)
        assert during_outage.status_code == 202

        dashboard.connect(SOCKET_URL, headers=headers)
        try:
            latest = telemetry.latest(client, "temperature", building_id, room_id)
            assert latest["value"] == 30.0, (
                "dashboard must reflect the reading ingested during the outage, "
                "not the pre-outage value, once connectivity is restored"
            )
        finally:
            dashboard.disconnect()
