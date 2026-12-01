-- a single-use code that grants a role in a domain to whoever redeems it first
create table invite_codes (
  id           uuid primary key default gen_random_uuid(),
  domain_id    uuid not null references domains(id) on delete cascade,
  code         text not null unique,
  role         text not null,
  created_by   uuid not null,
  expires_at   timestamptz not null,
  redeemed_by  uuid,
  redeemed_at  timestamptz,
  created_at   timestamptz not null default now()
);

create index invite_codes_domain_id_idx on invite_codes (domain_id);
