default:
    @just --choose

# all checks of the flake, with the test in a virtual machine
check:
    nix flake check -L

build:
    nix build -L .#pg2redis

# all tests, or only the steps with a word in the name: just test bullmq
test *words:
    bash tests/run_all.sh {{ words }}

fmt:
    cargo fmt --all
    nix fmt

lint:
    cargo clippy --lib -- -D warnings
    shellcheck -S warning -x -P tests tests/*.sh

# a temporary server until Ctrl-C
dev-server:
    bash tests/dev_server.sh

# pg2redis and Valkey with the same benchmark
bench:
    bash tests/bench.sh
