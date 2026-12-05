package authcontracts

import (
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"strconv"
	"strings"
	"testing"
	"time"
)

const testSecret = "test-secret"

func TestSigningSecret_RefusesAKeyUnder32Bytes(t *testing.T) {
	for raw, wantError := range map[string]bool{
		"":                      true,
		strings.Repeat("k", 31): true,
		strings.Repeat("k", 32): false,
	} {
		key, err := SigningSecret(raw)
		if (err != nil) != wantError || (err == nil && string(key) != raw) {
			t.Errorf("%d bytes: got key %q and error %v", len(raw), key, err)
		}
	}
}

// Pins the signed text, so every signer and verifier reads one format.
func TestSign_CoversMethodTargetTimestampAndBody(t *testing.T) {
	got := sign([]byte(testSecret), http.MethodPost, "/internal/domains", "1796400000", []byte(`{"name":"unibo"}`))
	if want := "838bb8f6ad44e6383044201ab32bcc04c64ad24baff0cd28f82587ad5f404f52"; got != want {
		t.Fatalf("got %q, want %q", got, want)
	}
}

func serveSigned(req *http.Request) (*httptest.ResponseRecorder, string) {
	var seen string
	rec := httptest.NewRecorder()
	RequireSignature([]byte(testSecret))(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		seen = string(body)
		w.WriteHeader(http.StatusNoContent)
	})).ServeHTTP(rec, req)
	return rec, seen
}

func TestRequireSignature_PassesASignedCallAndLeavesTheBodyReadable(t *testing.T) {
	body := `{"name":"unibo"}`
	req := httptest.NewRequest(http.MethodPost, "/internal/domains?dryRun=1", strings.NewReader(body))
	SignRequest(req, []byte(testSecret), []byte(body))

	rec, seen := serveSigned(req)
	if rec.Code != http.StatusNoContent || seen != body {
		t.Fatalf("got %d and body %q, want 204 and %q", rec.Code, seen, body)
	}
}

// A captured signature must work for its own request only, and only for a minute.
func TestRequireSignature_RefusesASignatureMadeForAnotherCall(t *testing.T) {
	signedBody := `{"status":"failed"}`
	signed := httptest.NewRequest(http.MethodPost, "/internal/organizations/org-a/status", nil)
	SignRequest(signed, []byte(testSecret), []byte(signedBody))
	stamp := func(offset time.Duration) string { return strconv.FormatInt(time.Now().Add(offset).Unix(), 10) }

	cases := []struct {
		name, method, target, body, timestamp, secret string
	}{
		{"another path", http.MethodPost, "/internal/organizations/org-b/status", signedBody, "", testSecret},
		{"another query", http.MethodPost, "/internal/organizations/org-a/status?x=1", signedBody, "", testSecret},
		{"another method", http.MethodPut, "/internal/organizations/org-a/status", signedBody, "", testSecret},
		{"another body", http.MethodPost, "/internal/organizations/org-a/status", `{"status":"ready"}`, "", testSecret},
		{"no timestamp", http.MethodPost, "/internal/organizations/org-a/status", signedBody, "none", testSecret},
		{"61 s old", http.MethodPost, "/internal/organizations/org-a/status", signedBody, stamp(-61 * time.Second), testSecret},
		{"61 s ahead", http.MethodPost, "/internal/organizations/org-a/status", signedBody, stamp(61 * time.Second), testSecret},
		{"another secret", http.MethodPost, "/internal/organizations/org-a/status", signedBody, "", "another-secret"},
	}
	for _, testCase := range cases {
		req := httptest.NewRequest(testCase.method, testCase.target, strings.NewReader(testCase.body))
		req.Header.Set(SignatureHeader, signed.Header.Get(SignatureHeader))
		req.Header.Set(SignatureTimestampHeader, signed.Header.Get(SignatureTimestampHeader))
		switch testCase.timestamp {
		case "":
		case "none":
			req.Header.Del(SignatureTimestampHeader)
		default:
			// signed correctly, only stale: the clock check alone must refuse it
			req.Header.Set(SignatureTimestampHeader, testCase.timestamp)
			req.Header.Set(SignatureHeader, sign([]byte(testSecret), testCase.method, testCase.target, testCase.timestamp, []byte(testCase.body)))
		}
		if testCase.secret != testSecret {
			SignRequest(req, []byte(testCase.secret), []byte(testCase.body))
		}
		if rec, _ := serveSigned(req); rec.Code != http.StatusForbidden {
			t.Errorf("%s: got %d, want 403", testCase.name, rec.Code)
		}
	}
}

func TestRequireSignature_MissingSignatureIs403BeforeReadingTheBody(t *testing.T) {
	req := httptest.NewRequest(http.MethodPost, "/internal/thing", errorReader{})
	if rec, _ := serveSigned(req); rec.Code != http.StatusForbidden {
		t.Fatalf("got %d, want 403", rec.Code)
	}
}

// Read before the signature is checked, so an unsigned caller must not be able to fill memory.
func TestRequireSignature_BodyOverOneMebibyteIs413(t *testing.T) {
	oversized := strings.NewReader(strings.Repeat("x", 1<<20+1))
	req := httptest.NewRequest(http.MethodPost, "/internal/thing", oversized)
	req.Header.Set(SignatureHeader, "forged")

	if rec, seen := serveSigned(req); rec.Code != http.StatusRequestEntityTooLarge || seen != "" {
		t.Fatalf("got %d, want 413 and the handler never run", rec.Code)
	}
}

// errorReader stands in for a connection that dies mid-body.
type errorReader struct{}

func (errorReader) Read([]byte) (int, error) { return 0, errors.New("connection reset") }

// A body that cannot be read is the caller's problem (400), not a rejected
// identity (403): the shared secret is fine, the transport broke.
func TestRequireSignature_UnreadableBodyIs400NotForbidden(t *testing.T) {
	req := httptest.NewRequest(http.MethodPost, "/internal/thing", errorReader{})
	req.Header.Set(SignatureHeader, "does-not-matter-we-never-get-there")

	if rec, _ := serveSigned(req); rec.Code != http.StatusBadRequest {
		t.Fatalf("got %d, want 400", rec.Code)
	}
}
