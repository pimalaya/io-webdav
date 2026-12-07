---
cairn: tasks
change: family-rulings-2026-12-07
---

# Tasks

- [x] Baseline: 353 tests passed and 13 ignored, clippy clean, feature checks, docs, fuzz build, guard 146 hits
- [x] Ruling 3: client.rs split into client/error.rs and client/std.rs, no re-export, doc examples and tests on the new paths
- [x] Ruling 2: `WebdavClientStdOptions` renamed `WebdavClientOptions`
- [x] Ruling 6: the layout guard exits 0 on src/, tests/ and examples/
- [x] Gate: 353 passed and 13 ignored, clippy clean, `--no-default-features` and each feature alone, docs with `-D warnings`, fuzz build, cairn conformant
- [x] Delta folded into cairn/spec (client.md, packaging.md), CHANGELOG, log, archived
