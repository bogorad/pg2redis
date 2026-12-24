# NixOS module: pg2redis in the PostgreSQL of services.postgresql.
{
  config,
  lib,
  pkgs,
  ...
}:

let
  cfg = config.services.pg2redis;
  postgresql = config.services.postgresql.package;
in
{
  options.services.pg2redis = {
    enable = lib.mkEnableOption "pg2redis, the Redis protocol inside PostgreSQL";

    package = lib.mkOption {
      type = lib.types.package;
      default = pkgs.callPackage ./package.nix { inherit postgresql; };
      defaultText = lib.literalExpression "pg2redis for config.services.postgresql.package";
      description = "The extension. It must be built for the PostgreSQL version of the server.";
    };

    bindAddress = lib.mkOption {
      type = lib.types.str;
      default = "127.0.0.1";
      description = "Address of the listener. The module does not open the firewall.";
    };

    port = lib.mkOption {
      type = lib.types.port;
      default = 6379;
      description = "TCP port of the listener. 0 disables it.";
    };

    database = lib.mkOption {
      type = lib.types.str;
      default = "redis";
      description = "Database for the tables of pg2redis. The module makes it.";
    };

    luaTimeLimitMs = lib.mkOption {
      type = lib.types.ints.between 0 600000;
      default = 300000;
      description = ''
        Time limit of one Lua script in milliseconds. 0 disables it. BullMQ empties a queue with
        one script, so a short limit makes this fail for a large queue.
      '';
    };

    unlogged = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Make UNLOGGED tables. They are fast and are empty after a crash. Tables that exist
        already keep their mode.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = lib.versionAtLeast postgresql.version "15";
        message = "pg2redis needs PostgreSQL 15 or newer.";
      }
    ];

    # Other settings of pg2redis go into services.postgresql.settings."pg_redis.<name>".
    services.postgresql = {
      enable = true;
      ensureDatabases = [ cfg.database ];
      extensions = _: [ cfg.package ];
      settings = {
        shared_preload_libraries = [ "pg_redis_core" ];
        "pg_redis.bind_address" = cfg.bindAddress;
        "pg_redis.database" = cfg.database;
        "pg_redis.lua_time_limit_ms" = cfg.luaTimeLimitMs;
        "pg_redis.port" = cfg.port;
        "pg_redis.unlogged" = cfg.unlogged;
      };
    };
  };
}
