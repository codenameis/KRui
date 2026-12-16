set windows-shell := ["powershell.exe", "-NoLogo", "-NoProfile", "-Command"]

fast:
    archgate fast

verify:
    archgate verify

audit:
    archgate audit --touched-only

deny:
    archgate deny

mutants:
    archgate mutants

merge-gate:
    archgate verify --workspace
    archgate deny
    archgate mutants
    archgate audit --touched-only
    cargo bench --workspace --no-run
