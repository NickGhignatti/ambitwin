package tenancyclient_test

import (
	"context"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	authcontracts "github.com/NickGhignatti/ambitwin/server/auth-contracts"
	"github.com/NickGhignatti/ambitwin/server/provisioner/internal/tenancyclient"
)

const secret = "test-secret"

func TestCreateDomain_SignsBodyAndSucceedsOn201(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/internal/domains" {
			t.Fatalf("unexpected path: %s", r.URL.Path)
		}
		body, _ := io.ReadAll(r.Body)
		if !authcontracts.VerifyRequest(r, []byte(secret), body) {
			t.Fatal("bad signature")
		}
		var payload map[string]string
		_ = json.Unmarshal(body, &payload)
		if payload["name"] != "unibo" || payload["joinPolicy"] != "open-via-idp" {
			t.Fatalf("got body %s", body)
		}
		w.WriteHeader(http.StatusCreated)
	}))
	defer srv.Close()

	c := tenancyclient.New(srv.URL, []byte(secret))
	if err := c.CreateDomain(context.Background(), "unibo", "UniBO", "open-via-idp"); err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
}

func TestCreateDomain_AlreadyExistsIsNotAnError(t *testing.T) {
	// A retried reconcile (e.g. the provisioner crashed after creating the
	// domain but before marking the org ready) must not fail forever.
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		http.Error(w, "domain already exists", http.StatusConflict)
	}))
	defer srv.Close()

	c := tenancyclient.New(srv.URL, []byte(secret))
	if err := c.CreateDomain(context.Background(), "unibo", "UniBO", "open-via-idp"); err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
}

func TestCreateDomain_ServerErrorIsAnError(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(http.StatusInternalServerError)
	}))
	defer srv.Close()

	c := tenancyclient.New(srv.URL, []byte(secret))
	if err := c.CreateDomain(context.Background(), "unibo", "UniBO", "open-via-idp"); err == nil {
		t.Fatal("expected an error on 500")
	}
}

func TestCreateDomain_UnreachableTenancyIsWrapped(t *testing.T) {
	c := tenancyclient.New("http://127.0.0.1:1", []byte(secret))

	err := c.CreateDomain(context.Background(), "unibo", "UniBO", "open-via-idp")

	if err == nil {
		t.Fatal("got nil, want a transport error")
	}
	if !strings.Contains(err.Error(), "tenancy unreachable") {
		t.Fatalf("got %q, want it wrapped as \"tenancy unreachable\"", err)
	}
}

func TestCreateDomain_UnparseableBaseURLFailsBeforeAnyRequest(t *testing.T) {
	c := tenancyclient.New("http://\x7f-control-char", []byte(secret))

	if err := c.CreateDomain(context.Background(), "unibo", "UniBO", "open-via-idp"); err == nil {
		t.Fatal("got nil, want a request-construction error")
	}
}
