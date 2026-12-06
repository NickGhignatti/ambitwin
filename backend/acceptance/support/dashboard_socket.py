import socketio

# imported by path: `socketio` binds `exceptions` only as a side effect of another submodule
from socketio.exceptions import TimeoutError as SocketIOTimeoutError


class DashboardSocket:
    """Stands in for the frontend's live connection: joins a building's room, waits for `telemetry`."""

    def __init__(self, building_id: str):
        self._building_id = building_id
        self._client = socketio.SimpleClient()

    def connect(self, url: str, headers: dict[str, str]) -> None:
        """Connects and blocks until socket confirms the room join.

        The join waits on digital-twin; a tick published before it is dropped with no replay.
        """
        self._client.connect(url, headers=headers, wait_timeout=10)
        ack = self._client.call(
            "subscribe_building", self._building_id, timeout=10
        )
        # `call` returns None on timeout: fail here, not with an AttributeError
        assert isinstance(ack, dict) and ack.get("subscribed") is True, (
            f"subscribe_building refused for {self._building_id}: {ack}"
        )

    def wait_for_telemetry(self, timeout: float = 10.0) -> dict:
        envelope = self.wait_for_tick(timeout=timeout)
        readings = envelope["readings"]
        assert len(readings) == 1, f"expected a single-reading tick, got {len(readings)}"
        return readings[0]

    def wait_for_tick(self, timeout: float = 10.0) -> dict:
        event, data = self._client.receive(timeout=timeout)
        assert event == "telemetry", f"expected a 'telemetry' event, got {event!r}"
        assert "readings" in data, f"telemetry is always a tick, got {data!r}"
        return data

    def drain_telemetry(self, idle_timeout: float = 5.0) -> int:
        """Counts `telemetry` events until `idle_timeout` passes with nothing new."""
        received = 0
        while True:
            try:
                event, _ = self._client.receive(timeout=idle_timeout)
            except SocketIOTimeoutError:
                return received
            if event == "telemetry":
                received += 1

    def disconnect(self) -> None:
        self._client.disconnect()
