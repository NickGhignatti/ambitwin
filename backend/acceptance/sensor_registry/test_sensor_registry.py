"""
AL-8: a staff member connects or removes sensors, in a room or outside every room.

Runs against the deployed telemetry image, so the migration that made sensor ids
server-generated and room_id nullable is exercised on a real boot, not only in
telemetry's own throwaway-database tests.
"""

import httpx
import pytest

from support import telemetry
from support.claims import gateway_claims_headers
from support.config import TELEMETRY_URL

STAFF = gateway_claims_headers(role="business_staff")
OUTSIDER = gateway_claims_headers(domain="other-domain")


@pytest.fixture()
def building() -> str:
    building_id, _ = telemetry.new_room()
    with httpx.Client(timeout=10.0) as client:
        client.put(
            f"{TELEMETRY_URL}/thresholds/buildings/{building_id}",
            headers=STAFF,
            json={"name": "Acceptance HQ", "rooms": [{"id": "lab", "name": "Lab"}]},
        ).raise_for_status()
    return building_id


def _sensors(client: httpx.Client, building_id: str) -> dict[str, dict]:
    response = client.get(f"{TELEMETRY_URL}/sensors/buildings/{building_id}", headers=STAFF)
    response.raise_for_status()
    return {sensor["sensorId"]: sensor for sensor in response.json()["data"]}


def test_a_sensor_batch_creates_moves_and_removes_sensors(building: str) -> None:
    url = f"{TELEMETRY_URL}/sensors/buildings/{building}"
    with httpx.Client(timeout=10.0) as client:
        created = client.post(
            url,
            headers=STAFF,
            json={"create": [
                {"ref": "lab-thermostat", "name": "Lab thermostat", "sensorType": "temperature", "roomId": "lab"},
                {"ref": "yard-router", "name": "Router yard", "sensorType": "people_count", "roomId": None},
            ]},
        )
        created.raise_for_status()
        ids = {sensor["ref"]: sensor["sensorId"] for sensor in created.json()["created"]}

        listed = _sensors(client, building)
        assert listed[ids["yard-router"]]["roomId"] is None
        assert listed[ids["lab-thermostat"]]["name"] == "Lab thermostat"

        client.post(
            url,
            headers=STAFF,
            json={"update": [{"sensorId": ids["yard-router"], "name": "Router lab", "roomId": "lab"}],
                  "delete": [ids["lab-thermostat"]]},
        ).raise_for_status()

        listed = _sensors(client, building)
        assert list(listed) == [ids["yard-router"]]
        assert listed[ids["yard-router"]]["roomId"] == "lab"
        assert listed[ids["yard-router"]]["name"] == "Router lab"


def test_a_sensor_batch_from_another_domain_is_forbidden(building: str) -> None:
    with httpx.Client(timeout=10.0) as client:
        response = client.post(
            f"{TELEMETRY_URL}/sensors/buildings/{building}",
            headers=OUTSIDER,
            json={"create": [{"ref": "intruder-thermostat", "name": "Intruder", "sensorType": "temperature"}]},
        )
        assert response.status_code == 403
        assert _sensors(client, building) == {}
