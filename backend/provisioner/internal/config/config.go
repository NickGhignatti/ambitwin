package config

import (
	"fmt"
	"os"
	"time"

	authcontracts "github.com/NickGhignatti/ambitwin/server/auth-contracts"
)

type Config struct {
	RegistryURL       string
	TenancyURL        string
	InternalSecret    []byte
	ReconcileInterval time.Duration
}

func Load() (Config, error) {
	registryURL := os.Getenv("REGISTRY_URL")
	if registryURL == "" {
		return Config{}, fmt.Errorf("REGISTRY_URL is required")
	}
	tenancyURL := os.Getenv("TENANCY_URL")
	if tenancyURL == "" {
		return Config{}, fmt.Errorf("TENANCY_URL is required")
	}
	secret, err := authcontracts.SigningSecret(os.Getenv("INTERNAL_SIGNING_SECRET"))
	if err != nil {
		return Config{}, err
	}
	return Config{
		RegistryURL: registryURL, TenancyURL: tenancyURL, InternalSecret: secret,
		ReconcileInterval: 15 * time.Second,
	}, nil
}
