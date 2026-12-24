# The extension for one PostgreSQL version. Use .override { postgresql = ...; } for another one.
{
  buildPgrxExtension,
  cargo-pgrx_0_20_1,
  lib,
  postgresql,
}:

buildPgrxExtension {
  inherit postgresql;
  cargo-pgrx = cargo-pgrx_0_20_1;

  pname = "pg2redis";
  version = (lib.importTOML ../Cargo.toml).package.version;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.lock
      ../Cargo.toml
      ../pg_redis_core.control
      ../sql
      ../src
    ];
  };
  # Update this after each change of Cargo.lock.
  cargoHash = "sha256-mc7xQaHYM0xiZJrQvJSyE5A9e59ARy+DNmN0sugJGnM=";

  # "cargo test" must install into the PostgreSQL store path, which is read-only.
  doCheck = false;

  meta = {
    description = "Redis protocol server in a PostgreSQL background worker";
    homepage = "https://github.com/bogorad/pg2redis";
    license = lib.licenses.mit;
    platforms = lib.platforms.linux;
  };
}
