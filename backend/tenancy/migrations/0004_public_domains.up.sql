-- is_public: listed in "browse domains"; separate from who may join
alter table domains add column is_public boolean not null default false;
create index domains_is_public_idx on domains (is_public) where is_public;
