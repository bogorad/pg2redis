# The module in a virtual machine, together with extensions from another module.
{ pkgs }:

pkgs.testers.runNixOSTest {
  name = "pg2redis";

  nodes.machine = {
    imports = [ ./module.nix ];
    services.pg2redis.enable = true;
    services.postgresql = {
      package = pkgs.postgresql_19;
      extensions = ps: [ ps.pgvector ];
      settings.shared_preload_libraries = [ "pg_stat_statements" ];
    };
    environment.systemPackages = [ pkgs.valkey ];
  };

  testScript = ''
    def sql(query, database="redis"):
        return machine.succeed(f'runuser -u postgres -- psql -XAt -d {database} -c "{query}"').strip()

    def redis(command):
        return machine.succeed(f"valkey-cli -p 6379 {command}").strip()

    def wait_for_ping():
        machine.wait_until_succeeds("valkey-cli -p 6379 ping | grep -qx PONG", timeout=60)

    machine.wait_for_unit("postgresql.target")
    wait_for_ping()

    with subtest("Other extensions of the same server work"):
        sql("CREATE EXTENSION vector; CREATE EXTENSION pg_stat_statements", "postgres")
        assert sql("SHOW shared_preload_libraries").count(",") == 1

    with subtest("All seven tables are UNLOGGED"):
        assert sql("SELECT count(*) FROM pg_class WHERE relname LIKE 'pg_redis%' AND relkind = 'r' AND relpersistence = 'u'") == "7"

    with subtest("Only local clients can connect"):
        machine.succeed("ss -Hltn sport = :6379 | grep -q 127.0.0.1:6379")

    with subtest("A normal restart keeps the data"):
        assert redis("set key before") == "OK"
        machine.succeed("systemctl restart postgresql.service")
        wait_for_ping()
        assert redis("get key") == "before"

    with subtest("After a crash of the worker the data is empty and the service comes back"):
        worker = sql("SELECT pid FROM pg_stat_activity WHERE backend_type LIKE '%RESP%'")
        machine.succeed(f"kill -9 {worker}")
        machine.wait_until_fails(f"kill -0 {worker}", timeout=30)
        wait_for_ping()
        assert redis("dbsize") == "0"
        assert redis("set key after") == "OK"
        assert redis("get key") == "after"
  '';
}
