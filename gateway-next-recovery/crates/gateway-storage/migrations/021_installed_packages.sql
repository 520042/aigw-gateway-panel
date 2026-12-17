-- Additive: installed community package versions. The tarball is kept as bytes so
-- a later runtime can materialise exactly the artefact that was verified; this
-- migration does not execute, extract or activate anything.
CREATE TABLE installed_packages (
    id TEXT PRIMARY KEY,
    package TEXT NOT NULL,
    version TEXT NOT NULL,
    integrity TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    installed_at INTEGER NOT NULL,
    active INTEGER NOT NULL DEFAULT 0,
    disabled_at INTEGER,
    manifest TEXT NOT NULL,
    files TEXT NOT NULL,
    tarball BLOB NOT NULL,
    UNIQUE(package, version)
);

CREATE INDEX installed_packages_by_package ON installed_packages(package);

-- One active version per package. Two concurrent enables cannot both win, and a
-- failed activation leaves the previous row untouched because the update runs in
-- a single transaction.
CREATE UNIQUE INDEX installed_packages_one_active
    ON installed_packages(package) WHERE active = 1;
