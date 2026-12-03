CREATE TABLE dm_catalog_meta (
    schema_version UINTEGER PRIMARY KEY
);

CREATE TABLE plugins (
    id VARCHAR PRIMARY KEY,
    api_version UINTEGER NOT NULL,
    name VARCHAR NOT NULL,
    local_command VARCHAR,
    declared_command VARCHAR,
    description VARCHAR NOT NULL,
    version VARCHAR NOT NULL,
    origin VARCHAR NOT NULL CHECK (origin IN ('github', 'file', 'release')),
    source VARCHAR NOT NULL,
    executable VARCHAR NOT NULL,
    release_tag VARCHAR,
    legacy_id VARCHAR,
    legacy_data_dir BOOLEAN DEFAULT false NOT NULL,
    capabilities VARCHAR DEFAULT '' NOT NULL,
    revision VARCHAR,
    package VARCHAR,
    bin VARCHAR,
    checked_at UBIGINT,
    latest VARCHAR,
    CHECK ((checked_at IS NULL) = (latest IS NULL))
);
