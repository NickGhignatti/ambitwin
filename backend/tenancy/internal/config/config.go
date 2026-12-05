package config

import (
	"fmt"
	"os"

	authcontracts "github.com/NickGhignatti/ambitwin/server/auth-contracts"
)

type Config struct {
	Addr           string
	DatabaseURL    string
	InternalSecret []byte
}

func Load() (Config, error) {
	dbURL := os.Getenv("DATABASE_URL")
	if dbURL == "" {
		return Config{}, fmt.Errorf("DATABASE_URL is required")
	}
	secret, err := authcontracts.SigningSecret(os.Getenv("INTERNAL_SIGNING_SECRET"))
	if err != nil {
		return Config{}, err
	}

	addr := os.Getenv("ADDR")
	if addr == "" {
		addr = ":3000"
	}

	return Config{
		Addr:           addr,
		DatabaseURL:    dbURL,
		InternalSecret: secret,
	}, nil
}
