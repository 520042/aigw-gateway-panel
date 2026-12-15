-- Operator-set options for one installed package.
--
-- Magpie lets a plugin declare defaults in `magpie.options` and the operator
-- override them in the plugin's row; a middleware or a routing strategy reads
-- them from `ctx.options`. Keeping them beside the package (not inside its
-- tarball) is what makes an override survive an update.
CREATE TABLE package_options (
    package_id TEXT PRIMARY KEY,
    options TEXT NOT NULL,
    updated_at INTEGER NOT NULL CHECK (updated_at >= 0)
);
