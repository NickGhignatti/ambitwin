import os


# Defaults match this suite's own docker-compose.integration.yml (compose
# service-name DNS, internal port 3000 every one of these services listens
# on) — the primary supported way to run this suite is `just test integration`,
# which sets these explicitly anyway.
TELEMETRY_URL = os.environ.get("TELEMETRY_URL", "http://telemetry:3000")
SOCKET_URL = os.environ.get("SOCKET_URL", "http://socket:3000")
DASHBOARD_URL = os.environ.get("DASHBOARD_URL", "http://dashboard:3000")
TELEMETRY_INGEST_SECRET = os.environ.get("TELEMETRY_INGEST_SECRET", "integration-ingest-secret-0123456789")

# The Caddy container, mounting the real infra/Caddyfile itself. Every constant
# above addresses a service directly, so the edge is not in their path — see
# backend/acceptance/edge/ for the tests that deliberately go through it.
EDGE_URL = os.environ.get("EDGE_URL", "http://gateway")
