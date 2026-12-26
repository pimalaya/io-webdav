---
cairn: delta
change: a-collection-listing-returns-what-it-could-not-read
---

# Delta

## ADDED Requirements

### Requirement: A collection listing returns the rows it could not read
(carddav, caldav) The listing of the address books or of the calendars of a home set SHALL return beside its collections every row answered with a status other than 2xx and 404 as an unreadable entry, in the order met, carrying its id, its href and its status. The row of the home set itself SHALL be neither a collection nor an entry, whatever its status, and so SHALL a collection of another kind.

#### Scenario: An address book the server cannot answer for
- GIVEN a home set of two address books, the server answering the second with `<status>HTTP/1.1 503 Service Unavailable</status>`
- WHEN the address books are listed
- THEN the first is listed and the second is an unreadable entry carrying the status 503

## MODIFIED Requirements

None.

## REMOVED Requirements

None.
