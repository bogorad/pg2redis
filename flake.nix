{
  description = "pg2redis: the Redis protocol inside PostgreSQL";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      forAllSystems =
        f:
        nixpkgs.lib.genAttrs [ "aarch64-linux" "x86_64-linux" ] (
          system: f nixpkgs.legacyPackages.${system}
        );
    in
    {
      # pkgs.pg2redis for PostgreSQL 19. Other versions: pkgs.pg2redis.override { postgresql = ...; }
      overlays.default = final: _prev: {
        pg2redis = final.callPackage ./nix/package.nix { postgresql = final.postgresql_19; };
      };

      nixosModules.default = ./nix/module.nix;

      packages = forAllSystems (pkgs: rec {
        default = pg2redis;
        pg2redis = pkgs.callPackage ./nix/package.nix { postgresql = pkgs.postgresql_19; };
        # PostgreSQL 19 with the extension, for tests and for a server without NixOS.
        postgresql = pkgs.postgresql_19.withPackages (_: [ pg2redis ]);
      });

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            # build
            cargo
            cargo-pgrx_0_20_1
            clippy
            postgresql_19
            postgresql_19.pg_config
            rustc
            rustfmt
            rustPlatform.bindgenHook
            # tests
            go
            gradle
            jdk
            netcat-openbsd
            nodejs
            openssl
            ruby
            valkey
            (python3.withPackages (ps: [
              ps.fastapi
              ps.httpx
              ps.psycopg
              ps.pytest
              ps.pytest-asyncio
              ps.redis
            ]))
            # tools
            just
            nixfmt
            shellcheck
          ];
          # The same settings as in buildPgrxExtension, for cargo build and cargo clippy.
          CLANG_PATH = "${pkgs.lib.getBin pkgs.clang.cc}/bin/clang";
          PGRX_PG_SYS_SKIP_BINDING_REWRITE = "1";
          shellHook = ''
            # pgrx does not accept the option -frandom-seed of Nix.
            export NIX_CFLAGS_COMPILE="$(sed -E 's/-frandom-seed=[^ ]*//g' <<< "$NIX_CFLAGS_COMPILE")"
            export BINDGEN_EXTRA_CLANG_ARGS="$(sed -E 's/-frandom-seed=[^ ]*//g' <<< "$BINDGEN_EXTRA_CLANG_ARGS")"
            export PGRX_HOME="$PWD/.pgrx"
            if [ ! -f "$PGRX_HOME/config.toml" ]; then
              mkdir -p "$PGRX_HOME"
              printf '[configs]\npg19 = "%s"\n' "$(command -v pg_config)" > "$PGRX_HOME/config.toml"
            fi
          '';
        };
      });

      checks = forAllSystems (pkgs: {
        package = self.packages.${pkgs.stdenv.hostPlatform.system}.pg2redis;
        vm = import ./nix/vm-test.nix { inherit pkgs; };
        format =
          pkgs.runCommand "pg2redis-format"
            {
              nativeBuildInputs = [
                pkgs.nixfmt
                pkgs.rustfmt
                pkgs.shellcheck
              ];
            }
            ''
              nixfmt --check ${./flake.nix} ${./nix}/*.nix
              rustfmt --check --edition 2021 ${./src}/lib.rs
              shellcheck -S warning -x -P ${./tests} ${./tests}/*.sh
              touch $out
            '';
      });

      formatter = forAllSystems (pkgs: pkgs.nixfmt-tree);
    };
}
