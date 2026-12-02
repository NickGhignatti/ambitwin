package signedhttp_test

import (
	"context"
	"io"
	"net/http"
	"net/http/httptest"
	"testing"

	authcontracts "github.com/NickGhignatti/ambitwin/server/auth-contracts"
	"github.com/NickGhignatti/ambitwin/server/provisioner/internal/signedhttp"
)

var secret = []byte("test-secret")

func TestSend_SignsTheBodyAndMarksOnlyABodyAsJSON(t *testing.T) {
	cases := []struct {
		method          string
		body            []byte
		wantContentType string
	}{
		{http.MethodPost, []byte(`{"status":"ready"}`), "application/json"},
		{http.MethodGet, nil, ""},
	}
	for _, testCase := range cases {
		server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			received, _ := io.ReadAll(r.Body)
			if !authcontracts.Verify(secret, received, r.Header.Get(authcontracts.SignatureHeader)) {
				t.Errorf("%s: signature does not match the body", testCase.method)
			}
			if got := r.Header.Get("Content-Type"); got != testCase.wantContentType {
				t.Errorf("%s: got Content-Type %q, want %q", testCase.method, got, testCase.wantContentType)
			}
		}))
		response, err := signedhttp.New(server.URL, secret).Send(context.Background(), testCase.method, "/anything", testCase.body)
		if err != nil {
			t.Fatalf("%s: unexpected error: %v", testCase.method, err)
		}
		response.Body.Close()
		server.Close()
	}
}
