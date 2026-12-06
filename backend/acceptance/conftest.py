import pytest

from support.config import DASHBOARD_URL
from support.http_client import wait_until_ready


@pytest.fixture(scope="session", autouse=True)
def _services_ready() -> None:
    """dashboard has no compose healthcheck, so poll its /health once per session."""
    wait_until_ready(f"{DASHBOARD_URL}/health")
