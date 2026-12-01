package service

import (
	"context"
	"errors"

	"github.com/NickGhignatti/ambitwin/server/registry/internal/store"
)

var (
	ErrNotFound            = store.ErrNotFound
	ErrNameTaken           = store.ErrNameTaken
	ErrConflict            = store.ErrConflict
	ErrInvalidTier         = errors.New("invalid tier")
	ErrInvalidIdentityMode = errors.New("invalid identity mode")
)

var (
	validTiers         = map[string]bool{"pooled": true, "dedicated": true, "on-prem": true}
	validIdentityModes = map[string]bool{"platform": true, "byo-idp": true}
)

type Service struct {
	store store.Store
}

func New(s store.Store) *Service {
	return &Service{store: s}
}

type SignupInput struct {
	Name         string
	DisplayName  string
	Tier         string
	IdentityMode string // "" defaults to "platform"
	Issuer       string
}

// Signup creates an organization in "provisioning" state for the provisioner's reconcile
// loop to pick up; registry itself only holds the system of record.
func (s *Service) Signup(ctx context.Context, in SignupInput) (store.Organization, error) {
	if !validTiers[in.Tier] {
		return store.Organization{}, ErrInvalidTier
	}
	identityMode := in.IdentityMode
	if identityMode == "" {
		identityMode = "platform"
	}
	if !validIdentityModes[identityMode] {
		return store.Organization{}, ErrInvalidIdentityMode
	}
	return s.store.Create(ctx, store.Organization{
		Name: in.Name, DisplayName: in.DisplayName, Tier: in.Tier,
		IdentityMode: identityMode, Issuer: in.Issuer,
		LicenseStatus: "active", Status: "provisioning",
	})
}

func (s *Service) Get(ctx context.Context, id string) (store.Organization, error) {
	return s.store.Get(ctx, id)
}

func (s *Service) Pending(ctx context.Context) ([]store.Organization, error) {
	return s.store.Pending(ctx)
}

func (s *Service) MarkReady(ctx context.Context, id string) error {
	return s.store.SetStatus(ctx, id, "ready", "")
}

func (s *Service) MarkFailed(ctx context.Context, id, detail string) error {
	return s.store.SetStatus(ctx, id, "failed", detail)
}

func (s *Service) Suspend(ctx context.Context, id string) error {
	return s.store.Suspend(ctx, id)
}
