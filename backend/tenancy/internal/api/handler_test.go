package api_test

import (
	"bytes"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"log"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"testing"

	"github.com/go-chi/chi/v5"

	"github.com/NickGhignatti/ambitwin/server/tenancy/internal/api"
	"github.com/NickGhignatti/ambitwin/server/tenancy/internal/service"
	"github.com/NickGhignatti/ambitwin/server/tenancy/internal/storefake"
)

const internalSecret = "test-internal-secret"

func newTestServer(t *testing.T) (http.Handler, *storefake.Fake) {
	t.Helper()
	fake := storefake.New()
	svc := service.New(fake)

	r := chi.NewRouter()
	api.Mount(r, svc, []byte(internalSecret))
	return r, fake
}

// signUser builds the base64 x-gateway-claims header the mesh injects after verifying the
// gateway JWT once at the edge; RequireMeshClaims decodes it directly, no signing needed here.
func signUser(t *testing.T, accountID string, memberships []map[string]string) string {
	t.Helper()
	payload := map[string]any{
		"sub": accountID, "accountName": accountID, "sid": "sid-1",
		"memberships": memberships,
	}
	raw, err := json.Marshal(payload)
	if err != nil {
		t.Fatalf("marshaling claims: %v", err)
	}
	return base64.StdEncoding.EncodeToString(raw)
}

func signedInternalRequest(t *testing.T, method, path string, body []byte) *http.Request {
	t.Helper()
	mac := hmac.New(sha256.New, []byte(internalSecret))
	mac.Write(body)
	sig := hex.EncodeToString(mac.Sum(nil))

	req := httptest.NewRequest(method, path, bytes.NewReader(body))
	req.Header.Set("X-Signature", sig)
	req.Header.Set("Content-Type", "application/json")
	return req
}

const (
	admin    = "11111111-1111-1111-1111-111111111111"
	member   = "22222222-2222-2222-2222-222222222222"
	outsider = "33333333-3333-3333-3333-333333333333"
)

func adminOf(domain string) []map[string]string {
	return []map[string]string{{"domain": domain, "role": "business_admin"}}
}

func customerOf(domain string) []map[string]string {
	return []map[string]string{{"domain": domain, "role": "standard_customer"}}
}

func userRequest(t *testing.T, method, path, accountID string, memberships []map[string]string, body []byte) *http.Request {
	t.Helper()
	req := httptest.NewRequest(method, path, bytes.NewReader(body))
	req.Header.Set("x-gateway-claims", signUser(t, accountID, memberships))
	req.Header.Set("Content-Type", "application/json")
	return req
}

func do(r http.Handler, req *http.Request) *httptest.ResponseRecorder {
	rec := httptest.NewRecorder()
	r.ServeHTTP(rec, req)
	return rec
}

func TestInternalMemberships_RejectsMissingSignature(t *testing.T) {
	r, _ := newTestServer(t)
	rec := do(r, httptest.NewRequest(http.MethodGet, "/internal/memberships?accountId="+admin, nil))
	if rec.Code != http.StatusForbidden {
		t.Fatalf("got %d, want 403", rec.Code)
	}
}

func TestInternalMemberships_EmptyForNewAccount(t *testing.T) {
	r, _ := newTestServer(t)
	rec := do(r, signedInternalRequest(t, http.MethodGet, "/internal/memberships?accountId="+member, nil))
	if rec.Code != http.StatusOK {
		t.Fatalf("got %d, want 200: %s", rec.Code, rec.Body.String())
	}
	if roles := rolesOf(t, r, member); len(roles) != 0 {
		t.Fatalf("got %v, want no memberships", roles)
	}
}

func TestCreateOwnDomain_CreatorBecomesBusinessAdmin(t *testing.T) {
	r, _ := newTestServer(t)
	rec := do(r, userRequest(t, http.MethodPost, "/domains", admin, nil, []byte(`{"name":"acme","displayName":"Acme Inc"}`)))
	if rec.Code != http.StatusCreated {
		t.Fatalf("got %d, want 201: %s", rec.Code, rec.Body.String())
	}
	if roles := rolesOf(t, r, admin); len(roles) != 1 || roles[0] != "business_admin" {
		t.Fatalf("got %v, want the creator as business_admin", roles)
	}
}

func TestCreateOwnDomain_RejectsExistingName(t *testing.T) {
	r, _ := newTestServer(t)
	seedDomain(t, r, "acme", "")
	rec := do(r, userRequest(t, http.MethodPost, "/domains", member, nil, []byte(`{"name":"acme","displayName":"Not Acme"}`)))
	if rec.Code != http.StatusConflict {
		t.Fatalf("got %d, want 409", rec.Code)
	}
}

func TestCreateOwnDomain_RequiresAuthentication(t *testing.T) {
	r, _ := newTestServer(t)
	rec := do(r, httptest.NewRequest(http.MethodPost, "/domains", bytes.NewReader([]byte(`{"name":"acme","displayName":"Acme"}`))))
	if rec.Code != http.StatusUnauthorized {
		t.Fatalf("got %d, want 401", rec.Code)
	}
}

func TestCreateSubdomain_RequiresBusinessAdminOfParent(t *testing.T) {
	r, _ := newTestServer(t)
	seedDomain(t, r, "acme", "")
	body := []byte(`{"name":"acme-eng","displayName":"Eng"}`)

	if rec := do(r, userRequest(t, http.MethodPost, "/domains/acme/subdomains", member, customerOf("acme"), body)); rec.Code != http.StatusForbidden {
		t.Fatalf("standard_customer: got %d, want 403", rec.Code)
	}
	if rec := do(r, userRequest(t, http.MethodPost, "/domains/acme/subdomains", admin, adminOf("acme"), body)); rec.Code != http.StatusCreated {
		t.Fatalf("business_admin: got %d, want 201: %s", rec.Code, rec.Body.String())
	}
}

func TestListSubdomains_OnlyAuthenticationRequired(t *testing.T) {
	r, _ := newTestServer(t)
	seedDomain(t, r, "acme", "")
	do(r, userRequest(t, http.MethodPost, "/domains/acme/subdomains", admin, adminOf("acme"), []byte(`{"name":"acme-eng","displayName":"Eng"}`)))

	rec := do(r, userRequest(t, http.MethodGet, "/domains/acme/subdomains", outsider, nil, nil))
	if rec.Code != http.StatusOK {
		t.Fatalf("got %d, want 200: %s", rec.Code, rec.Body.String())
	}
	var subdomains []map[string]string
	_ = json.Unmarshal(rec.Body.Bytes(), &subdomains)
	if len(subdomains) != 1 || subdomains[0]["name"] != "acme-eng" {
		t.Fatalf("got %+v", subdomains)
	}
}

func TestInviteCode_CreateAndRedeem_GrantsTheStatedRole(t *testing.T) {
	r, _ := newTestServer(t)
	seedDomain(t, r, "acme", "")
	createRec := do(r, userRequest(t, http.MethodPost, "/domains/acme/invite-codes", admin, adminOf("acme"), []byte(`{"role":"business_staff"}`)))
	if createRec.Code != http.StatusCreated {
		t.Fatalf("create invite code: got %d, want 201: %s", createRec.Code, createRec.Body.String())
	}
	var created map[string]string
	_ = json.Unmarshal(createRec.Body.Bytes(), &created)

	redeemRec := do(r, userRequest(t, http.MethodPost, "/invite-codes/"+created["code"]+"/redeem", member, nil, nil))
	if redeemRec.Code != http.StatusNoContent {
		t.Fatalf("redeem: got %d, want 204: %s", redeemRec.Code, redeemRec.Body.String())
	}
	if roles := rolesOf(t, r, member); len(roles) != 1 || roles[0] != "business_staff" {
		t.Fatalf("got %v, want the redeemer as business_staff", roles)
	}
}

func TestInviteCode_CreateRequiresBusinessAdmin(t *testing.T) {
	r, _ := newTestServer(t)
	seedDomain(t, r, "acme", "")
	rec := do(r, userRequest(t, http.MethodPost, "/domains/acme/invite-codes", member, customerOf("acme"), []byte(`{"role":"business_staff"}`)))
	if rec.Code != http.StatusForbidden {
		t.Fatalf("got %d, want 403", rec.Code)
	}
}

func TestInviteCode_RedeemUnknownCodeIsBadRequest(t *testing.T) {
	r, _ := newTestServer(t)
	rec := do(r, userRequest(t, http.MethodPost, "/invite-codes/not-a-real-code/redeem", admin, nil, nil))
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("got %d, want 400", rec.Code)
	}
}

// a non-UUID accountId must stop here: Postgres's `uuid` column would turn it into a 500
func TestInternalMemberships_RejectsMissingOrMalformedAccountID(t *testing.T) {
	for _, query := range []string{"", "?accountId=", "?accountId=not-a-uuid"} {
		r, _ := newTestServer(t)
		if rec := do(r, signedInternalRequest(t, http.MethodGet, "/internal/memberships"+query, nil)); rec.Code != http.StatusBadRequest {
			t.Errorf("%q: got %d, want 400", query, rec.Code)
		}
	}
}

func TestInternalProvision_RejectsMalformedAccountID(t *testing.T) {
	r, _ := newTestServer(t)
	body := []byte(`{"accountId":"not-a-uuid","domainName":"unibo","role":"standard_customer"}`)
	if rec := do(r, signedInternalRequest(t, http.MethodPost, "/internal/provision", body)); rec.Code != http.StatusBadRequest {
		t.Fatalf("got %d, want 400", rec.Code)
	}
}

func TestInternalDomainsAndProvision_JITFlow(t *testing.T) {
	r, _ := newTestServer(t)
	seedDomain(t, r, "unibo", "open-via-idp")

	body := []byte(`{"accountId":"` + member + `","domainName":"unibo","role":"standard_customer","externalId":"eppn:mario@unibo.it"}`)
	if rec := do(r, signedInternalRequest(t, http.MethodPost, "/internal/provision", body)); rec.Code != http.StatusNoContent {
		t.Fatalf("provision: got %d, want 204: %s", rec.Code, rec.Body.String())
	}

	rec := do(r, signedInternalRequest(t, http.MethodGet, "/internal/memberships?accountId="+member, nil))
	var memberships []map[string]any
	_ = json.Unmarshal(rec.Body.Bytes(), &memberships)
	if len(memberships) != 1 || memberships[0]["domain"] != "unibo" {
		t.Fatalf("got %+v, want one unibo membership", memberships)
	}
}

func TestInternalProvision_RespectsInviteOnlyPolicy(t *testing.T) {
	r, _ := newTestServer(t)
	seedDomain(t, r, "acme", "invite-only")
	body := []byte(`{"accountId":"` + admin + `","domainName":"acme","role":"standard_customer"}`)
	if rec := do(r, signedInternalRequest(t, http.MethodPost, "/internal/provision", body)); rec.Code != http.StatusForbidden {
		t.Fatalf("got %d, want 403 (domain is invite-only)", rec.Code)
	}
}

func TestJoinDomain_EndUserSelfService(t *testing.T) {
	r, _ := newTestServer(t)
	seedDomain(t, r, "unibo", "open-via-idp")
	rec := do(r, userRequest(t, http.MethodPost, "/domains/unibo/join", admin, nil, []byte(`{"role":"standard_customer"}`)))
	if rec.Code != http.StatusNoContent {
		t.Fatalf("got %d, want 204: %s", rec.Code, rec.Body.String())
	}
}

func TestJoinDomain_RequiresAuthentication(t *testing.T) {
	r, _ := newTestServer(t)
	rec := do(r, httptest.NewRequest(http.MethodPost, "/domains/unibo/join", bytes.NewReader([]byte(`{"role":"standard_customer"}`))))
	if rec.Code != http.StatusUnauthorized {
		t.Fatalf("got %d, want 401", rec.Code)
	}
}

func TestInviteMember_RequiresBusinessAdminInThatDomain(t *testing.T) {
	r, _ := newTestServer(t)
	seedDomain(t, r, "acme", "invite-only")
	body := []byte(`{"accountId":"` + member + `","role":"business_staff"}`)

	if rec := do(r, userRequest(t, http.MethodPost, "/domains/acme/invite", outsider, customerOf("acme"), body)); rec.Code != http.StatusForbidden {
		t.Fatalf("standard_customer invite: got %d, want 403", rec.Code)
	}
	if rec := do(r, userRequest(t, http.MethodPost, "/domains/acme/invite", admin, adminOf("acme"), body)); rec.Code != http.StatusNoContent {
		t.Fatalf("business_admin invite: got %d, want 204: %s", rec.Code, rec.Body.String())
	}
}

func TestInviteMember_AdminInAnotherDomainCannotInviteHere(t *testing.T) {
	r, _ := newTestServer(t)
	seedDomain(t, r, "acme", "invite-only")
	seedDomain(t, r, "other-co", "invite-only")

	body := []byte(`{"accountId":"` + member + `","role":"business_staff"}`)
	rec := do(r, userRequest(t, http.MethodPost, "/domains/acme/invite", admin, adminOf("other-co"), body))
	if rec.Code != http.StatusForbidden {
		t.Fatalf("got %d, want 403 (cross-tenant admin must not leak permissions)", rec.Code)
	}
}

func TestLeaveDomain_SelfLeaveAlwaysAllowed(t *testing.T) {
	r, _ := newTestServer(t)
	seedDomain(t, r, "unibo", "open-via-idp")
	do(r, userRequest(t, http.MethodPost, "/domains/unibo/join", admin, nil, []byte(`{"role":"standard_customer"}`)))

	rec := do(r, userRequest(t, http.MethodDelete, "/domains/unibo/members/"+admin, admin, nil, nil))
	if rec.Code != http.StatusNoContent {
		t.Fatalf("got %d, want 204: %s", rec.Code, rec.Body.String())
	}
}

func TestListPublicDomains_OnlyListsPublicOnesWithMemberCounts(t *testing.T) {
	r, _ := newTestServer(t)
	do(r, userRequest(t, http.MethodPost, "/domains", admin, nil, []byte(`{"name":"unibo","displayName":"UniBO","isPublic":true}`)))
	do(r, userRequest(t, http.MethodPost, "/domains", admin, nil, []byte(`{"name":"acme","displayName":"Acme"}`)))

	rec := do(r, userRequest(t, http.MethodGet, "/domains", admin, nil, nil))
	if rec.Code != http.StatusOK {
		t.Fatalf("got %d, want 200: %s", rec.Code, rec.Body.String())
	}
	var domains []map[string]any
	_ = json.Unmarshal(rec.Body.Bytes(), &domains)
	if len(domains) != 1 || domains[0]["name"] != "unibo" {
		t.Fatalf("got %+v, want only the public unibo domain", domains)
	}
	if domains[0]["memberCount"].(float64) != 1 {
		t.Fatalf("got %+v, want memberCount 1 (the creator)", domains[0])
	}
}

func TestListPublicDomains_RequiresAuthentication(t *testing.T) {
	r, _ := newTestServer(t)
	if rec := do(r, httptest.NewRequest(http.MethodGet, "/domains", nil)); rec.Code != http.StatusUnauthorized {
		t.Fatalf("got %d, want 401", rec.Code)
	}
}

func TestMyMemberships_ReturnsFreshMembershipsForTheCaller(t *testing.T) {
	r, _ := newTestServer(t)
	seedDomain(t, r, "unibo", "open-via-idp")
	do(r, userRequest(t, http.MethodPost, "/domains/unibo/join", admin, nil, []byte(`{"role":"standard_customer"}`)))

	rec := do(r, userRequest(t, http.MethodGet, "/me/memberships", admin, nil, nil))
	if rec.Code != http.StatusOK {
		t.Fatalf("got %d, want 200: %s", rec.Code, rec.Body.String())
	}
	var memberships []map[string]any
	_ = json.Unmarshal(rec.Body.Bytes(), &memberships)
	if len(memberships) != 1 || memberships[0]["domain"] != "unibo" || memberships[0]["role"] != "standard_customer" {
		t.Fatalf("got %+v, want one unibo/standard_customer membership", memberships)
	}
}

func TestMyMemberships_RequiresAuthentication(t *testing.T) {
	r, _ := newTestServer(t)
	if rec := do(r, httptest.NewRequest(http.MethodGet, "/me/memberships", nil)); rec.Code != http.StatusUnauthorized {
		t.Fatalf("got %d, want 401", rec.Code)
	}
}

func TestLeaveDomain_CannotRemoveSomeoneElseWithoutBusinessAdmin(t *testing.T) {
	r, _ := newTestServer(t)
	seedDomain(t, r, "unibo", "open-via-idp")
	rec := do(r, userRequest(t, http.MethodDelete, "/domains/unibo/members/"+member, outsider, customerOf("unibo"), nil))
	if rec.Code != http.StatusForbidden {
		t.Fatalf("got %d, want 403", rec.Code)
	}
}

// --- bad input is 400, an outage 500: the caller retries one and not the other ---

func TestInternalCreateDomain_RejectsMalformedBody(t *testing.T) {
	r, _ := newTestServer(t)
	rec := do(r, signedInternalRequest(t, http.MethodPost, "/internal/domains", []byte("{not json")))
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("got %d, want 400", rec.Code)
	}
}

func TestInternalCreateDomain_StoreFailureIs500(t *testing.T) {
	r, fake := newTestServer(t)
	fake.FailOn = map[string]error{"CreateDomain": errors.New("connection refused")}
	body, _ := json.Marshal(map[string]string{"name": "unibo", "displayName": "UniBO", "joinPolicy": "open-via-idp"})

	rec := do(r, signedInternalRequest(t, http.MethodPost, "/internal/domains", body))

	if rec.Code != http.StatusInternalServerError {
		t.Fatalf("got %d, want 500: %s", rec.Code, rec.Body.String())
	}
}

func TestInternalProvision_RejectsMalformedBody(t *testing.T) {
	r, _ := newTestServer(t)
	rec := do(r, signedInternalRequest(t, http.MethodPost, "/internal/provision", []byte("{not json")))
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("got %d, want 400", rec.Code)
	}
}

func TestInternalMemberships_StoreFailureIs500(t *testing.T) {
	r, fake := newTestServer(t)
	fake.FailOn = map[string]error{"MembershipsFor": errors.New("connection refused")}

	rec := do(r, signedInternalRequest(t, http.MethodGet, "/internal/memberships?accountId="+admin, nil))

	if rec.Code != http.StatusInternalServerError {
		t.Fatalf("got %d, want 500: %s", rec.Code, rec.Body.String())
	}
}

func TestCreateOwnDomain_RejectsMalformedBody(t *testing.T) {
	r, _ := newTestServer(t)
	rec := do(r, userRequest(t, http.MethodPost, "/domains", admin, nil, []byte("{not json")))
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("got %d, want 400", rec.Code)
	}
}

func TestCreateOwnDomain_RequiresNameAndDisplayName(t *testing.T) {
	r, _ := newTestServer(t)
	for _, body := range []string{`{"displayName":"UniBO"}`, `{"name":"unibo"}`, `{}`} {
		rec := do(r, userRequest(t, http.MethodPost, "/domains", admin, nil, []byte(body)))
		if rec.Code != http.StatusBadRequest {
			t.Fatalf("body %s: got %d, want 400", body, rec.Code)
		}
	}
}

func TestCreateOwnDomain_StoreFailureIs500(t *testing.T) {
	r, fake := newTestServer(t)
	fake.FailOn = map[string]error{"CreateDomain": errors.New("connection refused")}
	body := []byte(`{"name":"unibo","displayName":"UniBO"}`)

	rec := do(r, userRequest(t, http.MethodPost, "/domains", admin, nil, body))

	if rec.Code != http.StatusInternalServerError {
		t.Fatalf("got %d, want 500: %s", rec.Code, rec.Body.String())
	}
}

func TestListPublicDomains_StoreFailureIs500(t *testing.T) {
	r, fake := newTestServer(t)
	fake.FailOn = map[string]error{"PublicDomains": errors.New("connection refused")}

	rec := do(r, userRequest(t, http.MethodGet, "/domains", admin, nil, nil))

	if rec.Code != http.StatusInternalServerError {
		t.Fatalf("got %d, want 500: %s", rec.Code, rec.Body.String())
	}
}

func TestStoreFailureIsLogged(t *testing.T) {
	var logged bytes.Buffer
	log.SetOutput(&logged)
	t.Cleanup(func() { log.SetOutput(os.Stderr) })
	r, fake := newTestServer(t)
	fake.FailOn = map[string]error{"PublicDomains": errors.New("connection refused")}

	do(r, userRequest(t, http.MethodGet, "/domains", admin, nil, nil))

	if !strings.Contains(logged.String(), "connection refused") {
		t.Fatalf("log %q does not name the cause", logged.String())
	}
}

func TestMyMemberships_StoreFailureIs500(t *testing.T) {
	r, fake := newTestServer(t)
	fake.FailOn = map[string]error{"MembershipsFor": errors.New("connection refused")}

	rec := do(r, userRequest(t, http.MethodGet, "/me/memberships", admin, nil, nil))

	if rec.Code != http.StatusInternalServerError {
		t.Fatalf("got %d, want 500: %s", rec.Code, rec.Body.String())
	}
}

// the body is read only after the admin check, so this needs an admin caller
func TestInviteMember_RejectsMalformedBodyOnceAuthorised(t *testing.T) {
	r, _ := newTestServer(t)
	rec := do(r, userRequest(t, http.MethodPost, "/domains/acme/invite", admin, adminOf("acme"), []byte("{not json")))
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("got %d, want 400: %s", rec.Code, rec.Body.String())
	}
}

func TestInviteMember_RejectsMalformedAccountID(t *testing.T) {
	r, _ := newTestServer(t)
	body := []byte(`{"accountId":"not-a-uuid","role":"standard_customer"}`)
	rec := do(r, userRequest(t, http.MethodPost, "/domains/acme/invite", admin, adminOf("acme"), body))
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("got %d, want 400: %s", rec.Code, rec.Body.String())
	}
}

func TestCreateSubdomain_RejectsMalformedBody(t *testing.T) {
	r, _ := newTestServer(t)
	rec := do(r, userRequest(t, http.MethodPost, "/domains/acme/subdomains", admin, adminOf("acme"), []byte("{not json")))
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("got %d, want 400: %s", rec.Code, rec.Body.String())
	}
}

func TestCreateSubdomain_RequiresNameAndDisplayName(t *testing.T) {
	r, _ := newTestServer(t)
	rec := do(r, userRequest(t, http.MethodPost, "/domains/acme/subdomains", admin, adminOf("acme"), []byte(`{"name":"eng"}`)))
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("got %d, want 400: %s", rec.Code, rec.Body.String())
	}
}

func TestCreateInviteCode_RejectsMalformedBody(t *testing.T) {
	r, _ := newTestServer(t)
	rec := do(r, userRequest(t, http.MethodPost, "/domains/acme/invite-codes", admin, adminOf("acme"), []byte("{not json")))
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("got %d, want 400: %s", rec.Code, rec.Body.String())
	}
}

// The identity check ("am I removing myself?") compares against the URL segment,
// so a non-UUID must be rejected before it is ever compared to the caller's sub.
func TestLeaveDomain_RejectsMalformedAccountID(t *testing.T) {
	r, _ := newTestServer(t)
	rec := do(r, userRequest(t, http.MethodDelete, "/domains/acme/members/not-a-uuid", admin, adminOf("acme"), nil))
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("got %d, want 400: %s", rec.Code, rec.Body.String())
	}
}

func TestListSubdomains_UnknownDomainIs404(t *testing.T) {
	r, _ := newTestServer(t)
	rec := do(r, userRequest(t, http.MethodGet, "/domains/no-such-domain/subdomains", admin, nil, nil))
	if rec.Code != http.StatusNotFound {
		t.Fatalf("got %d, want 404: %s", rec.Code, rec.Body.String())
	}
}

func TestJoinDomain_BodyIsOptionalButMustParse(t *testing.T) {
	for body, want := range map[string]int{"": http.StatusNoContent, `{"role":`: http.StatusBadRequest} {
		r, _ := newTestServer(t)
		do(r, signedInternalRequest(t, http.MethodPost, "/internal/domains", []byte(`{"name":"unibo","displayName":"UniBO","joinPolicy":"open-via-idp"}`)))

		rec := do(r, userRequest(t, http.MethodPost, "/domains/unibo/join", admin, nil, []byte(body)))

		if rec.Code != want {
			t.Errorf("body %q: got %d, want %d: %s", body, rec.Code, want, rec.Body.String())
		}
	}
}

func TestJoinDomain_UnknownDomainIs404(t *testing.T) {
	r, _ := newTestServer(t)
	rec := do(r, userRequest(t, http.MethodPost, "/domains/no-such-domain/join", admin, nil, []byte(`{}`)))
	if rec.Code != http.StatusNotFound {
		t.Fatalf("got %d, want 404: %s", rec.Code, rec.Body.String())
	}
}

// the last admin cannot leave: 409, so the caller knows it can act on it
func TestLeaveDomain_LastAdminIs409(t *testing.T) {
	r, _ := newTestServer(t)
	create := []byte(`{"name":"acme","displayName":"Acme"}`)
	if rec := do(r, userRequest(t, http.MethodPost, "/domains", admin, nil, create)); rec.Code != http.StatusCreated {
		t.Fatalf("create domain: got %d: %s", rec.Code, rec.Body.String())
	}

	rec := do(r, userRequest(t, http.MethodDelete, "/domains/acme/members/"+admin, admin, adminOf("acme"), nil))

	if rec.Code != http.StatusConflict {
		t.Fatalf("got %d, want 409: %s", rec.Code, rec.Body.String())
	}
}

func TestInternalMemberships_RejectsEmptyAccountID(t *testing.T) {
	r, _ := newTestServer(t)
	rec := do(r, signedInternalRequest(t, http.MethodGet, "/internal/memberships?accountId=", nil))
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("got %d, want 400: %s", rec.Code, rec.Body.String())
	}
}

// The three admin-gated writes each surface a service error through writeErr;
// an unknown domain must reach the caller as 404, not as a 500.
func TestAdminWrites_UnknownDomainIs404(t *testing.T) {
	cases := []struct {
		name, method, path string
		body               []byte
	}{
		{"invite", http.MethodPost, "/domains/no-such-domain/invite", []byte(`{"accountId":"` + admin + `","role":"standard_customer"}`)},
		{"create subdomain", http.MethodPost, "/domains/no-such-domain/subdomains", []byte(`{"name":"eng","displayName":"Eng"}`)},
		{"create invite code", http.MethodPost, "/domains/no-such-domain/invite-codes", []byte(`{"role":"standard_customer"}`)},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			r, _ := newTestServer(t)
			rec := do(r, userRequest(t, tc.method, tc.path, admin, adminOf("no-such-domain"), tc.body))
			if rec.Code != http.StatusNotFound {
				t.Fatalf("got %d, want 404: %s", rec.Code, rec.Body.String())
			}
		})
	}
}
