//! # PROPFIND bodies
//!
//! [`parse_propfind`] reads the body of a `PROPFIND` request (RFC 4918
//! §9.1) into the [`WebdavPropSelection`] it asks for.

use alloc::vec::Vec;

use crate::{
    rfc4918::DAV,
    server::body::{WebdavBodyParseError, WebdavPropSelection, parse_tree},
};

/// Parses a `PROPFIND` request body (RFC 4918 §14.20), an empty one asking
/// for every property (§9.1).
pub fn parse_propfind(body: &[u8]) -> Result<WebdavPropSelection, WebdavBodyParseError> {
    let Some(tree) = parse_tree(body)? else {
        return Ok(WebdavPropSelection::AllProp(Vec::new()));
    };

    tree.expect_root(DAV.uri, "propfind")?;
    tree.selection(&tree.root)
        .ok_or(WebdavBodyParseError::Missing("prop"))
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use crate::server::{name::WebdavPropName, propfind::*};

    #[test]
    fn propfind_reads_the_rfc_4918_examples() {
        let named = br#"<?xml version="1.0" encoding="utf-8" ?>
     <propfind xmlns="DAV:">
       <prop xmlns:R="http://ns.example.com/boxschema/">
         <R:bigbox/>
         <R:author/>
         <R:DingALing/>
         <R:Random/>
       </prop>
     </propfind>"#;
        let WebdavPropSelection::Prop(names) = parse_propfind(named).unwrap() else {
            panic!("not a prop selection");
        };
        let locals: Vec<_> = names.iter().map(|n| n.local()).collect();
        assert_eq!(locals, ["bigbox", "author", "DingALing", "Random"]);
        assert!(
            names
                .iter()
                .all(|n| n.ns() == "http://ns.example.com/boxschema/")
        );

        let propname = br#"<?xml version="1.0" encoding="utf-8" ?>
     <propfind xmlns="DAV:"><propname/></propfind>"#;
        assert_eq!(
            parse_propfind(propname).unwrap(),
            WebdavPropSelection::PropName
        );

        let allprop = br#"<?xml version="1.0" encoding="utf-8" ?>
     <D:propfind xmlns:D="DAV:">
       <D:allprop/>
       <D:include>
         <D:supported-live-property-set/>
         <D:supported-report-set/>
       </D:include>
     </D:propfind>"#;
        let WebdavPropSelection::AllProp(include) = parse_propfind(allprop).unwrap() else {
            panic!("not allprop");
        };
        assert_eq!(include[1], WebdavPropName::SupportedReportSet);

        assert_eq!(
            parse_propfind(b"").unwrap(),
            WebdavPropSelection::AllProp(vec![])
        );
        assert_eq!(
            parse_propfind(b"<D:propfind xmlns:D=\"DAV:\"/>").unwrap_err(),
            WebdavBodyParseError::Missing("prop")
        );
        assert!(matches!(
            parse_propfind(b"<propfind/>").unwrap_err(),
            WebdavBodyParseError::UnexpectedRoot(_)
        ));
    }
}
