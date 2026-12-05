package authpolicy

import (
	"encoding/json"
	"os"
	"strings"
	"testing"

	"github.com/cedar-policy/cedar-go"

	authcontracts "github.com/NickGhignatti/ambitwin/server/auth-contracts"
)

type conformanceCase struct {
	Name        string                     `json:"name"`
	Memberships []authcontracts.Membership `json:"memberships"`
	Action      string                     `json:"action"`
	Domain      string                     `json:"domain"`
	Context     map[string]int64           `json:"context"`
	Expected    string                     `json:"expected"`
}

type conformanceFile struct {
	Cases []conformanceCase `json:"cases"`
}

// TestConformance runs the golden fixture shared with every other language binding through
// the real cedar-go engine, so one policy bundle decides alike everywhere.
func TestConformance(t *testing.T) {
	raw, err := os.ReadFile("fixtures/conformance.json")
	if err != nil {
		t.Fatalf("reading fixtures/conformance.json: %v", err)
	}
	var f conformanceFile
	if err := json.Unmarshal(raw, &f); err != nil {
		t.Fatalf("parsing fixtures/conformance.json: %v", err)
	}
	if len(f.Cases) == 0 {
		t.Fatal("conformance.json has no cases")
	}

	for _, tc := range f.Cases {
		t.Run(tc.Name, func(t *testing.T) {
			// read from the schema, so a typo in the fixture fails instead of silently denying
			if !strings.Contains(schemaText, "action "+tc.Action+" ") {
				t.Fatalf("unknown action %q in fixture", tc.Action)
			}
			context := cedar.RecordMap{}
			for name, value := range tc.Context {
				context[cedar.String(name)] = cedar.Long(value)
			}
			got := authorize(tc.Memberships, tc.Action, tc.Domain, context)

			want := tc.Expected == "allow"
			if got != want {
				t.Errorf("%s: got allow=%v, want allow=%v", tc.Name, got, want)
			}
		})
	}
}
