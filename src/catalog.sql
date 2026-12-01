CREATE TABLE dm_catalog_meta (
    schema_version UINTEGER PRIMARY KEY,
    builtin_version VARCHAR NOT NULL
);

CREATE TABLE plugins (
    id VARCHAR PRIMARY KEY,
    api_version UINTEGER NOT NULL,
    name VARCHAR NOT NULL,
    description VARCHAR NOT NULL,
    version VARCHAR NOT NULL,
    origin VARCHAR NOT NULL CHECK (origin IN ('builtin', 'github', 'file')),
    source VARCHAR,
    executable VARCHAR,
    revision VARCHAR,
    package VARCHAR,
    bin VARCHAR,
    checked_at UBIGINT,
    latest VARCHAR,
    CHECK ((checked_at IS NULL) = (latest IS NULL)),
    CHECK ((origin = 'builtin' AND source IS NULL AND executable IS NULL) OR
           (origin <> 'builtin' AND source IS NOT NULL AND executable IS NOT NULL))
);
