---
cairn: spec
capability: discovery
status: current
---

# Discovery

Resolving where a user's collections live, starting from the DAV context root and ending at a per-protocol home set. The context root itself is resolved upstream, by io-pim-discovery running RFC 6764.

### Requirement: Current user principal
The crate SHALL discover the current user principal URL from the DAV context root via the current-user-principal property (RFC 5397), resolved against the URL the request ended at.

### Requirement: Home set resolution
The per-protocol home set SHALL be discovered from the principal URL, calendar-home-set for CalDAV and addressbook-home-set for CardDAV, resolved against the URL the request ended at. Each SHALL yield nothing rather than fail when the multistatus carries no matching href. The property holds any number of hrefs (RFC 4791 section 6.2.1, RFC 6352 section 7.1.1): each SHALL be read as its own element, and the first non-empty one SHALL be the home set returned. A property holding no href element at all SHALL be read as its trimmed text, for the servers that write the path bare. An href whose path is opaque SHALL be read as none (webdav-core, "A resolved path keeps the origin of its base").

#### Scenario: A principal with two home sets
- GIVEN a principal whose home set property names two hrefs
- WHEN the home set is discovered
- THEN the first href is returned, resolved against the principal URL the request went to

#### Scenario: A home set written as bare text
- GIVEN a principal whose home set property holds a path and no href element
- WHEN the home set is discovered
- THEN that path is returned, resolved against the principal URL the request went to

#### Scenario: A home set found at the relocation
- GIVEN a home set discovery the server redirects to another origin, which names the relative home set `calendars/`
- WHEN the host decides to follow
- THEN the home set is `calendars/` under the redirect target

### Requirement: Redirects surfaced
Discovery coroutines SHALL ask the host to decide a redirect, proposing to stop, follow it as the host decides, and fail with the redirect target when it is not followed. Providers relocate the context root, and only the caller, through its host, decides to go there. A discovery SHALL resolve the href it finds against the URL its request ended at, the target of the last redirect followed, whatever its origin, a relative href not starting with a slash included (RFC 4918 section 8.3), and SHALL give that URL beside what it found.

#### Scenario: Provider relocates the context root
- GIVEN a PROPFIND against the configured context root
- WHEN the server answers 301 with a Location on another authority
- THEN the host is asked, `Stop` proposed, and, leaving it to io-http's layer, the coroutine fails with the redirect target and asks no further exchange

#### Scenario: A host following the relocation
- GIVEN a PROPFIND carrying a credential and a body, redirected by a 301 on the same origin then by a 308 to another authority
- WHEN the host decides `FollowWithAuth`, then `FollowWithoutAuth`
- THEN the same PROPFIND, body included, goes to each target, the credential only to the first, and no more than five redirects are followed

#### Scenario: A principal found at the relocation
- GIVEN a principal discovery the server redirects to another origin, which names the principal `/principals/alice/`
- WHEN the host decides to follow
- THEN the principal is `/principals/alice/` on that other origin, and the discovery gives the target as the URL it ended at
