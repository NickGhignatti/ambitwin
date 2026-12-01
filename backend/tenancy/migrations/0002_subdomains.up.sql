-- a subdomain has exactly one parent; deleting a parent deletes its subdomains
alter table domains add column parent_id uuid references domains(id) on delete cascade;
create index domains_parent_id_idx on domains (parent_id);
