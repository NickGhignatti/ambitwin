package registryclient

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"

	"github.com/NickGhignatti/ambitwin/server/provisioner/internal/reconciler"
	"github.com/NickGhignatti/ambitwin/server/provisioner/internal/signedhttp"
)

type Client struct {
	signed *signedhttp.Client
}

func New(baseURL string, secret []byte) *Client {
	return &Client{signed: signedhttp.New(baseURL, secret)}
}

func (c *Client) Pending(ctx context.Context) ([]reconciler.Organization, error) {
	resp, err := c.signed.Send(ctx, http.MethodGet, "/internal/organizations/pending", nil)
	if err != nil {
		return nil, fmt.Errorf("registry unreachable: %w", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("registry returned %d", resp.StatusCode)
	}

	var organizations []reconciler.Organization
	if err := json.NewDecoder(resp.Body).Decode(&organizations); err != nil {
		return nil, fmt.Errorf("decoding pending organizations: %w", err)
	}
	return organizations, nil
}

func (c *Client) setStatus(ctx context.Context, id string, status map[string]string) error {
	body, err := json.Marshal(status)
	if err != nil {
		return err
	}
	resp, err := c.signed.Send(ctx, http.MethodPost, "/internal/organizations/"+id+"/status", body)
	if err != nil {
		return fmt.Errorf("registry unreachable: %w", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusNoContent {
		return fmt.Errorf("registry returned %d", resp.StatusCode)
	}
	return nil
}

func (c *Client) MarkReady(ctx context.Context, id string) error {
	return c.setStatus(ctx, id, map[string]string{"status": "ready"})
}

func (c *Client) MarkFailed(ctx context.Context, id, detail string) error {
	return c.setStatus(ctx, id, map[string]string{"status": "failed", "detail": detail})
}
