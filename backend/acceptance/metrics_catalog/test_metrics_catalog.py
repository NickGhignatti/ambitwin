"""Dashboard's metric catalog (GET /): every registered sensor kind, each with a source."""

import httpx
import pytest

from support.claims import gateway_claims_headers
from support.config import DASHBOARD_URL


@pytest.fixture(scope="module")
def metrics_catalog() -> dict:
    with httpx.Client(timeout=10.0) as client:
        response = client.get(
            DASHBOARD_URL, headers=gateway_claims_headers()
        )
        response.raise_for_status()
        return response.json()


def test_contains_every_registered_sensor_metric(metrics_catalog: dict):
    """The frontend learns its columns only here: a missing metric is stored but unreachable."""
    keys = {metric["kind"] for metric in metrics_catalog["metrics"]}
    assert {
        "temperature",
        "people_count",
        "co2",
        "indoor_aqi",
        "humidity",
        "total_device_count",
        "ratio_device_count",
        "estimated_occupancy",
    } <= keys


def test_every_metric_has_a_source(metrics_catalog: dict):
    for metric in metrics_catalog["metrics"]:
        assert isinstance(metric["source"], str)
        assert len(metric["source"]) > 0
