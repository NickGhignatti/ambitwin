// Package authmiddleware verifies the internal RS256 JWT minted by claims-gateway.
package authmiddleware

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"net/http"
	"strings"

	"github.com/MicahParks/keyfunc/v3"
	"github.com/golang-jwt/jwt/v5"

	authcontracts "github.com/NickGhignatti/ambitwin/server/auth-contracts"
)

const CookieName = "authentication_token"

type contextKey struct{}

// Retrieves the claims RequireAuthentication verified and attached to the request context.
func FromContext(ctx context.Context) (authcontracts.StandardClaims, bool) {
	c, ok := ctx.Value(contextKey{}).(authcontracts.StandardClaims)
	return c, ok
}

func extractToken(r *http.Request) string {
	if header := r.Header.Get("Authorization"); strings.HasPrefix(header, "Bearer ") {
		return strings.TrimPrefix(header, "Bearer ")
	}
	if cookie, err := r.Cookie(CookieName); err == nil {
		return cookie.Value
	}
	return ""
}

// RequireAuthentication verifies the gateway JWT against its JWKS and pins the
// algorithm and issuer, rejecting alg-none/HS256 forgeries before trusting any claim.
func RequireAuthentication(jwks keyfunc.Keyfunc, issuer string) func(http.Handler) http.Handler {
	return func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			raw := extractToken(r)
			if raw == "" {
				http.Error(w, "unauthenticated", http.StatusUnauthorized)
				return
			}

			token, err := jwt.Parse(raw, jwks.Keyfunc,
				jwt.WithValidMethods([]string{"RS256"}), // token with a different alg
				jwt.WithIssuer(issuer),                  // token with a different signer
				jwt.WithExpirationRequired(),            // token that never expires
			)
			if err != nil || !token.Valid {
				http.Error(w, "invalid token", http.StatusUnauthorized)
				return
			}

			// a verified token is header.payload.signature
			claims, err := claimsFromPayload(strings.Split(raw, ".")[1])
			if err != nil {
				http.Error(w, "invalid token claims", http.StatusUnauthorized)
				return
			}

			ctx := context.WithValue(r.Context(), contextKey{}, claims)
			next.ServeHTTP(w, r.WithContext(ctx))
		})
	}
}

const GatewayClaimsHeader = "x-gateway-claims"

// RequireMeshClaims trusts the mesh-verified claims header instead of verifying a
// JWT itself. Claims-gateway's own routes (e.g. /me) still use RequireAuthentication.
func RequireMeshClaims() func(http.Handler) http.Handler {
	return func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			header := r.Header.Get(GatewayClaimsHeader)
			if header == "" {
				http.Error(w, "unauthenticated", http.StatusUnauthorized)
				return
			}

			claims, err := claimsFromPayload(header)
			if err != nil {
				http.Error(w, "invalid token claims", http.StatusUnauthorized)
				return
			}

			ctx := context.WithValue(r.Context(), contextKey{}, claims)
			next.ServeHTTP(w, r.WithContext(ctx))
		})
	}
}

// claimsFromPayload reads a JWT payload, unpadded base64url, the form both paths carry:
// the token's middle segment, or the header istio fills with it unchanged. It refuses
// anything that does not parse whole, and an empty sub, since every authz decision keys on it.
func claimsFromPayload(payload string) (authcontracts.StandardClaims, error) {
	var claims authcontracts.StandardClaims
	raw, err := base64.RawURLEncoding.DecodeString(payload)
	if err == nil {
		err = json.Unmarshal(raw, &claims)
	}
	if err == nil && claims.Sub == "" {
		err = errors.New("claims: sub is required")
	}
	return claims, err
}
