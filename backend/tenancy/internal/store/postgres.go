package store

import (
	"context"
	"errors"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgxpool"
)

const (
	pgUniqueViolation     = "23505"
	pgForeignKeyViolation = "23503"
)

type Postgres struct {
	pool *pgxpool.Pool
}

func NewPostgres(pool *pgxpool.Pool) *Postgres {
	return &Postgres{pool: pool}
}

func (p *Postgres) Pool() *pgxpool.Pool {
	return p.pool
}

// domainColumns reads parent_id as "" for a root domain, so no pointer is needed.
const domainColumns = `d.id, d.name, d.display_name, d.join_policy, coalesce(d.parent_id::text, ''), d.is_public`

func domainFields(d *Domain) []any {
	return []any{&d.ID, &d.Name, &d.DisplayName, &d.JoinPolicy, &d.ParentID, &d.IsPublic}
}

func scanDomain(row pgx.CollectableRow) (Domain, error) {
	var d Domain
	err := row.Scan(domainFields(&d)...)
	return d, err
}

func (p *Postgres) DomainByName(ctx context.Context, name string) (Domain, error) {
	var d Domain
	err := p.pool.QueryRow(ctx, `select `+domainColumns+` from domains d where d.name = $1`, name).Scan(domainFields(&d)...)
	if errors.Is(err, pgx.ErrNoRows) {
		return Domain{}, ErrNotFound
	}

	return d, err
}

func (p *Postgres) CreateDomain(ctx context.Context, d Domain) (Domain, error) {
	err := p.pool.QueryRow(ctx, `
		insert into domains (name, display_name, join_policy, parent_id, is_public)
		values ($1, $2, $3, $4, $5)
		returning id`,
		d.Name, d.DisplayName, d.JoinPolicy, nullableParentID(d), d.IsPublic,
	).Scan(&d.ID)
	if err != nil {
		return Domain{}, domainInsertError(err)
	}

	return d, nil
}

func (p *Postgres) CreateDomainWithAdmin(ctx context.Context, d Domain, admin Membership) (Domain, error) {
	// one statement is atomic: a failed membership insert rolls back the domain too
	err := p.pool.QueryRow(ctx, `
		with created as (
			insert into domains (name, display_name, join_policy, parent_id, is_public)
			values ($1, $2, $3, $4, $5)
			returning id
		), admin as (
			insert into memberships (account_id, domain_id, role, joined_via)
			select $6::uuid, id, $7, $8 from created
		)
		select id from created`,
		d.Name, d.DisplayName, d.JoinPolicy, nullableParentID(d), d.IsPublic,
		admin.AccountID, admin.Role, admin.JoinedVia,
	).Scan(&d.ID)
	if err != nil {
		return Domain{}, domainInsertError(err)
	}

	return d, nil
}

// nullableParentID sends a root domain's parent as NULL: "" is not a uuid.
func nullableParentID(d Domain) *string {
	if d.ParentID == "" {
		return nil
	}

	return &d.ParentID
}

func domainInsertError(err error) error {
	switch {
	case isUniqueViolation(err):
		return ErrAlreadyExists
	case isForeignKeyViolation(err):
		return ErrNotFound
	}

	return err
}

func (p *Postgres) SubdomainsOf(ctx context.Context, parentID string) ([]Domain, error) {
	rows, err := p.pool.Query(ctx, `select `+domainColumns+` from domains d where d.parent_id = $1`, parentID)
	if err != nil {
		return nil, err
	}

	return pgx.CollectRows(rows, scanDomain)
}

func (p *Postgres) PublicDomains(ctx context.Context) ([]Domain, error) {
	rows, err := p.pool.Query(ctx, `
		select `+domainColumns+`, count(m.account_id)
		from domains d
		left join memberships m on m.domain_id = d.id
		where d.is_public
		group by d.id
		order by d.name`)
	if err != nil {
		return nil, err
	}

	return pgx.CollectRows(rows, func(row pgx.CollectableRow) (Domain, error) {
		var d Domain
		err := row.Scan(append(domainFields(&d), &d.MemberCount)...)
		return d, err
	})
}

func isUniqueViolation(err error) bool {
	var pgErr *pgconn.PgError
	return errors.As(err, &pgErr) && pgErr.Code == pgUniqueViolation
}

func isForeignKeyViolation(err error) bool {
	var pgErr *pgconn.PgError
	return errors.As(err, &pgErr) && pgErr.Code == pgForeignKeyViolation
}

func (p *Postgres) CreateInviteCode(ctx context.Context, ic InviteCode) (InviteCode, error) {
	err := p.pool.QueryRow(ctx, `
		insert into invite_codes (domain_id, code, role, created_by, expires_at)
		values ($1, $2, $3, $4, $5)
		returning id`,
		ic.DomainID, ic.Code, ic.Role, ic.CreatedBy, ic.ExpiresAt,
	).Scan(&ic.ID)
	return ic, err
}

func (p *Postgres) InviteCode(ctx context.Context, code string) (InviteCode, error) {
	invite := InviteCode{Code: code}
	err := p.pool.QueryRow(ctx, `
		select c.id, c.domain_id, d.name, c.role, c.created_by, c.expires_at
		from invite_codes c
		join domains d on d.id = c.domain_id
		where c.code = $1 and c.redeemed_by is null and c.expires_at > now()`,
		code,
	).Scan(&invite.ID, &invite.DomainID, &invite.DomainName, &invite.Role, &invite.CreatedBy, &invite.ExpiresAt)
	if errors.Is(err, pgx.ErrNoRows) {
		return InviteCode{}, ErrInviteCodeInvalid
	}

	return invite, err
}

func (p *Postgres) RedeemInviteCode(ctx context.Context, code string, member Membership) error {
	// the update is the gate: a concurrent redeemer waits on the row lock, then matches nothing
	result, err := p.pool.Exec(ctx, `
		with redeemed as (
			update invite_codes
			set redeemed_by = $2, redeemed_at = now()
			where code = $1 and redeemed_by is null and expires_at > now()
			returning domain_id
		)
		insert into memberships (account_id, domain_id, role, joined_via)
		select $2::uuid, domain_id, $3, $4 from redeemed
		on conflict (account_id, domain_id) do update set role = excluded.role`,
		code, member.AccountID, member.Role, member.JoinedVia,
	)
	if err != nil {
		return err
	}

	if result.RowsAffected() == 0 {
		return ErrInviteCodeInvalid
	}

	return nil
}

func (p *Postgres) UpsertMembership(ctx context.Context, m Membership) error {
	_, err := p.pool.Exec(ctx, `
		insert into memberships (account_id, domain_id, role, external_id, joined_via)
		values ($1, $2, $3, nullif($4, ''), $5)
		on conflict (account_id, domain_id)
		do update set role = excluded.role, external_id = excluded.external_id, joined_via = excluded.joined_via`,
		m.AccountID, m.DomainID, m.Role, m.ExternalID, m.JoinedVia,
	)
	return err
}

func (p *Postgres) DeleteMembership(ctx context.Context, accountID, domainID string) error {
	_, err := p.pool.Exec(ctx,
		`delete from memberships where account_id = $1 and domain_id = $2`, accountID, domainID)
	return err
}

func (p *Postgres) MembershipsFor(ctx context.Context, accountID string) ([]Membership, error) {
	rows, err := p.pool.Query(ctx, `
		select m.account_id, m.domain_id, d.name, m.role, coalesce(m.external_id, ''), m.joined_via
		from memberships m
		join domains d on d.id = m.domain_id
		where m.account_id = $1`, accountID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var out []Membership
	for rows.Next() {
		var m Membership
		if err := rows.Scan(&m.AccountID, &m.DomainID, &m.DomainName, &m.Role, &m.ExternalID, &m.JoinedVia); err != nil {
			return nil, err
		}
		out = append(out, m)
	}
	return out, rows.Err()
}

func (p *Postgres) MembersOf(ctx context.Context, domainID string) ([]Membership, error) {
	rows, err := p.pool.Query(ctx, `
		select m.account_id, m.domain_id, d.name, m.role, coalesce(m.external_id, ''), m.joined_via
		from memberships m
		join domains d on d.id = m.domain_id
		where m.domain_id = $1`, domainID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var out []Membership
	for rows.Next() {
		var m Membership
		if err := rows.Scan(&m.AccountID, &m.DomainID, &m.DomainName, &m.Role, &m.ExternalID, &m.JoinedVia); err != nil {
			return nil, err
		}
		out = append(out, m)
	}
	return out, rows.Err()
}

var _ Store = (*Postgres)(nil)
