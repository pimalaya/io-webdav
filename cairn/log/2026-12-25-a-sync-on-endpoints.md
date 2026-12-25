---
cairn: log
change: a-sync-on-endpoints
landed: 2026-12-25
---

# The bindings list a collection for a sync

`CarddavPimConfig` and `CaldavPimConfig` implement io-pim's `PimSync`, taken from Neverest's connector; `WebdavPimRoot::Base` and `WebdavPimAuth::Header` are what Neverest configures. Neverest on it sends the same requests as v1.0.0 and leaves the same stores and servers on a local Radicale and Stalwart, for both protocols. BREAKING for an exhaustive match of either enum. Capability moved: pim.
