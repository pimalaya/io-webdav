//! # MKCOL and MKCALENDAR bodies
//!
//! [`parse_mkcol`] reads the body of an extended `MKCOL` (RFC 5689 §3) and
//! [`parse_mkcalendar`] the body of a `MKCALENDAR` (RFC 4791 §5.3.1), both
//! into the properties the new collection is created with.

use alloc::vec::Vec;

use crate::{
    rfc4791::calendar::CALDAV,
    rfc4918::DAV,
    server::body::{WebdavBodyParseError, WebdavPropElement, parse_tree},
};

/// Parses a `MKCOL` request body into the properties it sets, the
/// `DAV:resourcetype` included; an empty body sets none.
pub fn parse_mkcol(body: &[u8]) -> Result<Vec<WebdavPropElement>, WebdavBodyParseError> {
    let Some(tree) = parse_tree(body)? else {
        return Ok(Vec::new());
    };

    tree.expect_root(DAV.uri, "mkcol")?;
    Ok(tree.set_props(&tree.root))
}

/// Parses a `MKCALENDAR` request body into the properties it sets; an empty
/// body sets none.
pub fn parse_mkcalendar(body: &[u8]) -> Result<Vec<WebdavPropElement>, WebdavBodyParseError> {
    let Some(tree) = parse_tree(body)? else {
        return Ok(Vec::new());
    };

    tree.expect_root(CALDAV.uri, "mkcalendar")?;
    Ok(tree.set_props(&tree.root))
}

#[cfg(test)]
mod tests {
    use crate::server::mkcol::*;

    #[test]
    fn mkcol_and_mkcalendar_read_the_rfc_examples() {
        let mkcol = br#"<?xml version="1.0" encoding="utf-8" ?>
   <D:mkcol xmlns:D="DAV:"
                 xmlns:E="http://example.com/ns/">
     <D:set>
       <D:prop>
         <D:resourcetype>
           <D:collection/>
           <E:special-resource/>
         </D:resourcetype>
         <D:displayname>Special Resource</D:displayname>
       </D:prop>
     </D:set>
   </D:mkcol>"#;
        let props = parse_mkcol(mkcol).unwrap();
        assert_eq!(props[0].children[1].name.local, "special-resource");
        assert_eq!(props[1].text, "Special Resource");
        assert!(parse_mkcol(b"").unwrap().is_empty());

        let mkcalendar = br#"<?xml version="1.0" encoding="utf-8" ?>
   <C:mkcalendar xmlns:D="DAV:"
                 xmlns:C="urn:ietf:params:xml:ns:caldav">
     <D:set>
       <D:prop>
         <D:displayname>Lisa's Events</D:displayname>
         <C:calendar-description xml:lang="en"
   >Calendar restricted to events.</C:calendar-description>
         <C:supported-calendar-component-set>
           <C:comp name="VEVENT"/>
         </C:supported-calendar-component-set>
         <C:calendar-timezone><![CDATA[BEGIN:VCALENDAR
PRODID:-//Example Corp.//CalDAV Client//EN
END:VCALENDAR
]]></C:calendar-timezone>
       </D:prop>
     </D:set>
   </C:mkcalendar>"#;
        let props = parse_mkcalendar(mkcalendar).unwrap();
        assert_eq!(props.len(), 4);
        assert_eq!(props[0].text, "Lisa's Events");
        assert_eq!(props[1].text, "Calendar restricted to events.");
        assert_eq!(props[2].children[0].name_attr.as_deref(), Some("VEVENT"));
        assert!(props[3].text.starts_with("BEGIN:VCALENDAR\nPRODID"));
    }
}
