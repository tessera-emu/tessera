# <System name> test ROMs

<Which suites the core is checked against. They aren't included with Tessera,
and they run on your machine, not in CI.>

## Running them

```sh
tools/fetch-<id>-test-roms.sh
cargo test --release -p tessera-<id> --test test_roms -- --nocapture
```

| Suite | From | License |
|---|---|---|
| <Name> | <Link, and the version or commit pinned> | <License> |

<Which ROMs run on which model, and which are left out and why.>

## Known failures

`systems/<id>/tests/known-failures.txt` lists the ROMs the core doesn't pass
yet. <Why each group fails.>

## Results

As of <date>:

| Suite | Passed | What fails |
|---|---|---|
| <Name> | <n> of <n> | |
