// In-memory store.Store for unit-testing
package storefake

import (
	"context"
	"fmt"

	"github.com/NickGhignatti/ambitwin/server/registry/internal/store"
)

type Fake struct {
	orgs   map[string]store.Organization
	nextID int

	// set one to make that method fail (reaches the 500 branches)
	CreateErr    error
	PendingErr   error
	SetStatusErr error
	SuspendErr   error

	// every status written, in order: tests assert failed is never preceded by ready
	StatusWrites []string
}

func New() *Fake {
	return &Fake{orgs: map[string]store.Organization{}}
}

func (f *Fake) Create(_ context.Context, org store.Organization) (store.Organization, error) {
	if f.CreateErr != nil {
		return store.Organization{}, f.CreateErr
	}
	for _, existing := range f.orgs {
		if existing.Name == org.Name {
			return store.Organization{}, store.ErrNameTaken
		}
	}
	f.nextID++
	org.ID = fmt.Sprintf("org-%d", f.nextID)
	f.orgs[org.ID] = org
	return org, nil
}

func (f *Fake) Get(_ context.Context, id string) (store.Organization, error) {
	org, ok := f.orgs[id]
	if !ok {
		return store.Organization{}, store.ErrNotFound
	}
	return org, nil
}

func (f *Fake) Pending(_ context.Context) ([]store.Organization, error) {
	if f.PendingErr != nil {
		return nil, f.PendingErr
	}
	var out []store.Organization
	for _, org := range f.orgs {
		if org.Status == "provisioning" {
			out = append(out, org)
		}
	}
	return out, nil
}

func (f *Fake) SetStatus(_ context.Context, id, status, detail string) error {
	if f.SetStatusErr != nil {
		return f.SetStatusErr
	}
	org, ok := f.orgs[id]
	if !ok {
		return store.ErrNotFound
	}
	if org.Status != "provisioning" {
		return store.ErrConflict
	}
	f.StatusWrites = append(f.StatusWrites, status)
	org.Status, org.StatusDetail = status, detail
	f.orgs[id] = org
	return nil
}

func (f *Fake) Suspend(_ context.Context, id string) error {
	if f.SuspendErr != nil {
		return f.SuspendErr
	}
	org, ok := f.orgs[id]
	if !ok {
		return store.ErrNotFound
	}
	f.StatusWrites = append(f.StatusWrites, "suspended")
	org.LicenseStatus, org.Status, org.StatusDetail = "suspended", "suspended", ""
	f.orgs[id] = org
	return nil
}

var _ store.Store = (*Fake)(nil)
