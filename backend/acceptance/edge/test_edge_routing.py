"""Requests through Caddy, which mounts the real infra/Caddyfile; claims-gateway is a stub.

A 401 carrying EDGE_REJECTION_MARKER was refused by the edge; one without it, by telemetry.
"""

import httpx

from support import telemetry
from support.config import EDGE_URL

TELEMETRY_VIA_EDGE = f"{EDGE_URL}/telemetry"

# stubs/claims-gateway.conf's /verify response body.
EDGE_REJECTION_MARKER = "claims-gateway stub"


def test_ingest_crosses_the_edge_ungated():
    """Devices and simulators carry no user JWT. /telemetry/ingest is the single
    path the edge lets through unauthenticated; it is HMAC-verified inside
    telemetry instead (adapters/ingest_auth.rs).
    """
    building_id, room_id = telemetry.new_room()

    with httpx.Client(timeout=10.0) as client:
        response = telemetry.ingest_temperature(
            client,
            building_id,
            room_id,
            value=21.5,
            ingest_url=f"{TELEMETRY_VIA_EDGE}/ingest",
        )

    assert response.status_code == 202


def test_a_gated_route_without_claims_is_rejected_at_the_edge():
    with httpx.Client(timeout=10.0) as client:
        response = client.get(
            f"{TELEMETRY_VIA_EDGE}/temperature/latest",
            params={"building": "any-building", "roomId": "any-room"},
        )

    assert response.status_code == 401
    assert EDGE_REJECTION_MARKER in response.text


def test_the_ingest_ungate_is_an_exact_path_not_a_prefix():
    """Both edges ungate /telemetry/ingest as an exact path, so a sub-path needs claims.

    A new ingest sub-path belongs in the Caddyfile and istio-request-authentication.yml.
    """
    building_id, room_id = telemetry.new_room()

    with httpx.Client(timeout=10.0) as client:
        response = telemetry.ingest_temperature(
            client,
            building_id,
            room_id,
            value=21.5,
            ingest_url=f"{TELEMETRY_VIA_EDGE}/ingest/batch",
        )

    assert response.status_code == 401
    assert EDGE_REJECTION_MARKER in response.text


def test_tenancy_internal_routes_never_cross_the_edge():
    """tenancy's /internal/* trusts only a shared-secret signature, read before it is
    checked. The edge refuses the prefix before auth, so no outside caller reaches it.
    """
    with httpx.Client(timeout=10.0) as client:
        responses = [
            client.get(
                f"{EDGE_URL}/tenancy/internal/memberships", params={"accountId": "any"}
            ),
            client.post(f"{EDGE_URL}/tenancy/internal/domains", json={}),
        ]

    for response in responses:
        assert response.status_code == 403
        assert EDGE_REJECTION_MARKER not in response.text


def test_the_collector_read_crosses_the_edge_ungated():
    """A collector carries no user JWT either. /telemetry/collector is the second exact
    path both edges let through; telemetry verifies its signed timestamp itself. Unsigned,
    it must be refused by telemetry, not by the edge.
    """
    with httpx.Client(timeout=10.0) as client:
        signed = telemetry.read_collector(client, f"{TELEMETRY_VIA_EDGE}/collector")
        unsigned = telemetry.read_collector(
            client, f"{TELEMETRY_VIA_EDGE}/collector", signed=False
        )

    assert signed.status_code == 200
    assert "buildings" in signed.json()
    assert unsigned.status_code == 401
    assert EDGE_REJECTION_MARKER not in unsigned.text


def test_the_wifi_tick_crosses_the_edge_ungated():
    """A collector posts its Wi-Fi tick with no user JWT, body-signed like ingest.
    /telemetry/observations is the third exact path both edges let through, so an
    unsigned tick must be refused by telemetry, not by the edge.
    """
    with httpx.Client(timeout=10.0) as client:
        response = client.post(
            f"{TELEMETRY_VIA_EDGE}/observations", json={"buildingId": "any-building"}
        )

    assert response.status_code == 401
    assert EDGE_REJECTION_MARKER not in response.text
