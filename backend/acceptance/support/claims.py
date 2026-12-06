import base64
import json


def gateway_claims_headers(
    sub: str = "integration-tests",
    domain: str = "test-domain",
    role: str = "business_admin",
) -> dict[str, str]:
    """The `x-gateway-claims` header the edge injects: unpadded base64url JSON.

    Unsigned: services trust this header, and only claims-gateway verifies a token.
    """
    payload = {
        "sub": sub,
        "accountName": "integration-tests",
        "memberships": [{"domain": domain, "role": role}],
    }
    token = base64.urlsafe_b64encode(json.dumps(payload).encode()).rstrip(b"=").decode()
    return {"x-gateway-claims": token}
