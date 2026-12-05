package authcontracts

import (
	"encoding/json"
	"os"
	"testing"
)

// every language asserts this fixture, so a shape change fails here first
func TestFixtureConforms(t *testing.T) {
	raw, err := os.ReadFile("../../../schemas/fixtures/standard-claims.json")
	if err != nil {
		t.Fatalf("reading fixture: %v", err)
	}

	var claims StandardClaims
	if err := json.Unmarshal(raw, &claims); err != nil {
		t.Fatalf("fixture does not conform to StandardClaims: %v", err)
	}

	if claims.Sub == "" || claims.AccountName == "" || claims.SID == "" {
		t.Fatal("fixture is missing a required top-level field")
	}
	if len(claims.Memberships) == 0 {
		t.Fatal("fixture must carry at least one membership")
	}
	for _, m := range claims.Memberships {
		if m.Domain == "" || m.Role == "" {
			t.Fatal("fixture membership is missing domain or role")
		}
		if _, known := RoleWeights[m.Role]; !known {
			t.Fatalf("fixture uses role %q, not in RoleWeights", m.Role)
		}
	}
}
