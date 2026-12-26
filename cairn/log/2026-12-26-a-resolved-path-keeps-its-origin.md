---
cairn: log
change: a-resolved-path-keeps-its-origin
landed: 2026-12-26
---

# A resolved path keeps its origin

The audit before the merge had a server answer a home set of an opaque scheme, `x:http://other.example/steal/`: its path was joined as the URL it is, and the next request sent the credential there. The client of 0.14.0 kept one connection to the configured server, so only the unreleased one did.

- `resolve` checks the origin of what it joined, the last door before a request is built.
- `resolve_href` refuses an opaque path, so a discovery reads no home set rather than one it cannot reach, and a sync skips the row, as it does one outside the collection.

Capabilities touched: webdav-core.
