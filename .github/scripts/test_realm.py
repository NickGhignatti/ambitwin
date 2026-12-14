#!/usr/bin/env python3
"""Self-check for the Keycloak realm that goes to production. Run: python3 .github/scripts/test_realm.py"""

import json
from pathlib import Path

realm = json.loads(
    (Path(__file__).resolve().parents[2] / "infra/keycloak/realm-export.json").read_text()
)
clients = {client["clientId"]: client for client in realm["clients"]}


def test_gateway_may_call_the_admin_api():
    assert "kc-admin-api" in clients["cv-gateway"]["defaultClientScopes"]


def test_password_guessing_locks_the_account():
    assert realm["bruteForceProtected"] is True


def test_gateway_client_takes_no_browser_sign_in():
    gateway = clients["cv-gateway"]
    assert gateway["standardFlowEnabled"] is False
    assert "redirectUris" not in gateway and "webOrigins" not in gateway
    assert gateway["directAccessGrantsEnabled"] is True, "the app login form uses it"


def test_accounts_are_not_created_on_keycloak_pages():
    assert realm["registrationAllowed"] is False


if __name__ == "__main__":
    for name, check in list(globals().items()):
        if name.startswith("test_"):
            check()
            print("ok", name)
