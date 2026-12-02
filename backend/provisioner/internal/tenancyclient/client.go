package tenancyclient

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"

	"github.com/NickGhignatti/ambitwin/server/provisioner/internal/signedhttp"
)

type Client struct {
	signed *signedhttp.Client
}

func New(baseURL string, secret []byte) *Client {
	return &Client{signed: signedhttp.New(baseURL, secret)}
}

func (c *Client) CreateDomain(ctx context.Context, name, displayName, joinPolicy string) error {
	body, err := json.Marshal(map[string]string{
		"name": name, "displayName": displayName, "joinPolicy": joinPolicy,
	})
	if err != nil {
		return err
	}

	resp, err := c.signed.Send(ctx, http.MethodPost, "/internal/domains", body)
	if err != nil {
		return fmt.Errorf("tenancy unreachable: %w", err)
	}
	defer resp.Body.Close()

	// 409: a concurrent create of the same name won; the domain exists either way
	if resp.StatusCode == http.StatusCreated || resp.StatusCode == http.StatusConflict {
		return nil
	}
	return fmt.Errorf("tenancy returned %d", resp.StatusCode)
}
