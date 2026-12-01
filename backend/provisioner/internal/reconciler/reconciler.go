package reconciler

import (
	"context"
	"errors"
	"fmt"
)

type Organization struct {
	ID           string `json:"id"`
	Name         string `json:"name"`
	DisplayName  string `json:"displayName"`
	Tier         string `json:"tier"`
	IdentityMode string `json:"identityMode"` // "platform" | "byo-idp"
}

type RegistryClient interface {
	Pending(ctx context.Context) ([]Organization, error)
	MarkReady(ctx context.Context, id string) error
	MarkFailed(ctx context.Context, id, detail string) error
}

type TenancyClient interface {
	CreateDomain(ctx context.Context, name, displayName, joinPolicy string) error
}

type Reconciler struct {
	registry RegistryClient
	tenancy  TenancyClient
}

func New(registry RegistryClient, tenancy TenancyClient) *Reconciler {
	return &Reconciler{registry: registry, tenancy: tenancy}
}

func (r *Reconciler) ReconcileOnce(ctx context.Context) error {
	orgs, err := r.registry.Pending(ctx)
	if err != nil {
		return fmt.Errorf("listing pending organizations: %w", err)
	}

	var failures []error
	for _, org := range orgs {
		if err := r.reconcileOne(ctx, org); err != nil {
			failures = append(failures, fmt.Errorf("organization %s: %w", org.ID, err))
		}
	}
	return errors.Join(failures...)
}

func (r *Reconciler) reconcileOne(ctx context.Context, org Organization) error {
	if org.Tier != "pooled" {
		return r.registry.MarkFailed(ctx, org.ID,
			fmt.Sprintf("provisioner does not yet support tier %q (only pooled)", org.Tier))
	}

	// Only an org whose identity is federated to its own IdP (BYO-IdP) gets a
	// self-service-join domain.
	joinPolicy := "invite-only"
	if org.IdentityMode == "byo-idp" {
		joinPolicy = "open-via-idp"
	}

	if err := r.tenancy.CreateDomain(ctx, org.Name, org.DisplayName, joinPolicy); err != nil {
		return r.registry.MarkFailed(ctx, org.ID, "tenancy provisioning failed: "+err.Error())
	}

	return r.registry.MarkReady(ctx, org.ID)
}
