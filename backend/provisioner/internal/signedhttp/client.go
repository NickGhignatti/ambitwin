// Package signedhttp sends requests to the control-plane services, signed with the internal HMAC secret.
package signedhttp

import (
	"bytes"
	"context"
	"net/http"
	"time"

	authcontracts "github.com/NickGhignatti/ambitwin/server/auth-contracts"
)

// Client sends signed requests to one service. Each call is capped at 5 seconds:
// Go's default client has none, and a hung service would stall the reconcile loop silently.
type Client struct {
	baseURL    string
	secret     []byte
	httpClient *http.Client
}

func New(baseURL string, secret []byte) *Client {
	return &Client{baseURL: baseURL, secret: secret, httpClient: &http.Client{Timeout: 5 * time.Second}}
}

// Send signs body (nil for none), sends it to baseURL+path and returns the response.
// A non-nil body is sent as JSON. The caller checks the status and closes the body.
func (c *Client) Send(ctx context.Context, method, path string, body []byte) (*http.Response, error) {
	request, err := http.NewRequestWithContext(ctx, method, c.baseURL+path, bytes.NewReader(body))
	if err != nil {
		return nil, err
	}
	if body != nil {
		request.Header.Set("Content-Type", "application/json")
	}
	request.Header.Set(authcontracts.SignatureHeader, authcontracts.Sign(c.secret, body))
	return c.httpClient.Do(request)
}
