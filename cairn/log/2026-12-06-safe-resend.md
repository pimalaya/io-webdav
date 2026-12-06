---
cairn: log
change: safe-resend
landed: 2026-12-06
---

# A write lost with a reused connection is not sent again

io-webdav follows io-http's change of the same name (io-http `coroutine-v2` a9cc39d, its cairn/log/2026-12-06-safe-resend.md): the layer sends a request lost with a reused connection again only when its method is safe (`GET`, `HEAD`, `OPTIONS`, `TRACE`, `PROPFIND`, `REPORT`). A `PUT` or a `DELETE` lost that way is now written once and fails with the network error that lost it, which `WebdavClientError::http_send_error` finds, where it used to be resent and, its first attempt landed, to read a 412 (a create sent with `If-None-Match: *`, a write gated on `If-Match`) or a 404 (an ungated `DELETE`). The caller reads the resource again before sending the write again. The lock moved to io-http a9cc39d.

**Spec.** client.md: Closed connection lists the safe methods and fails every write with its network error, written once; the scenarios "A create resent after it landed" and "A delete resent after it landed" became "A create lost" and "A delete lost". Full client and Client trait pair say the same of the docs.

**Docs.** The trait pair, `WebdavClientStd`, and the docs of `calendar_delete`, `item_create`, `item_update`, `item_delete`, `addressbook_delete`, `card_create`, `card_update` and `card_delete`. The CHANGELOG `[Unreleased]` entry of the resend is amended in place.

**Tests.** `a_create_resent_after_it_landed_reads_412` and `a_delete_resent_after_it_landed_reads_404` became `a_create_lost_on_a_reused_connection_fails_with_the_network_error` and `a_delete_lost_on_a_reused_connection_fails_with_the_network_error`, asserting `Send(Eof)`, one write and one connection; both fail on io-http c496312. The tests of the resend machinery (`a_client_given_a_way_to_reconnect_resends_once`, `a_write_meeting_a_reset_socket_is_resent`, `a_read_meeting_a_reset_socket_is_resent`, `a_request_is_resent_once_at_most`, `a_failed_reconnect_surfaces`) run a `REPORT` enumeration in place of a `DELETE`, under their names.

The owner question of the coroutine-v2 change (whether the layer resends writes at all) is answered and ticked in its archived tasks.md.
