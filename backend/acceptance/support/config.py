import os


# defaults are the compose service names in docker-compose.integration.yml
TELEMETRY_URL = os.environ.get("TELEMETRY_URL", "http://telemetry:3000")
SOCKET_URL = os.environ.get("SOCKET_URL", "http://socket:3000")
DASHBOARD_URL = os.environ.get("DASHBOARD_URL", "http://dashboard:3000")
TELEMETRY_INGEST_SECRET = os.environ.get("TELEMETRY_INGEST_SECRET", "integration-ingest-secret-0123456789")

# the Caddy container; the urls above skip the edge
EDGE_URL = os.environ.get("EDGE_URL", "http://gateway")
