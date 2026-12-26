---
cairn: log
change: a-request-body-is-well-formed-and-bounded
landed: 2026-12-26
---

# A request body is well formed and bounded

The audit before the merge sent the server parsers what a stranger or a guest of a shared collection may send:

- a PROPPATCH of 100 KiB declaring a thousand namespaces and holding a thousand elements, each kept with every declaration: hundreds of megabytes;
- a dead property holding an undeclared entity, kept as sent, after which no client could parse a listing of the collection;
- an `If` header of one resource tag and thousands of lists, the tag copied in each.

The parser now refuses what is not well formed, bounds the declarations in scope, and shares the tag. Pimalaya Server is the one caller.

Capabilities touched: server.
