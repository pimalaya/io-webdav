//! # Request bodies
//!
//! The pieces every request body parser of [`crate::server`] shares: the
//! parse error, the property selection of a `PROPFIND` or `REPORT`, the
//! property element a `PROPPATCH`, `MKCOL` or `MKCALENDAR` sets, and the
//! namespace-aware element tree they are all read from.
//!
//! The tree is built over the scanner of the multistatus parsers, with every
//! prefix resolved to its namespace URI: a server matches names by namespace,
//! not by prefix. An element kept as raw XML is cut from the body as sent and
//! carries the namespace declarations it inherited, so it stands alone.

use core::{fmt, str};

use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec::Vec,
};

use crate::{
    rfc4791::calendar::CALDAV,
    rfc4918::{
        DAV, escape_attr,
        xml::{XmlEvent, XmlScanner, attr, decode_attr, decode_text, is_char},
    },
    rfc6352::addressbook::CARDDAV,
    server::{
        name::{WebdavName, WebdavPropName},
        report::CaldavTimeRange,
    },
};

/// Deepest element nesting a request body parser accepts.
pub const BODY_MAX_DEPTH: usize = 64;

/// Most namespace declarations a request body parser accepts in scope of
/// one element, each being written again on every element kept as raw XML.
pub const BODY_MAX_NAMESPACES: usize = 64;

/// Longest the prefixes and URIs in scope of one element may be, together.
pub const BODY_MAX_NAMESPACES_LEN: usize = 4096;

/// No declaration.
const NONE: usize = usize::MAX;

/// The XML namespace, bound to the `xml` prefix without a declaration.
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

/// The namespace of the declarations themselves, which none may name.
const XMLNS_NS: &str = "http://www.w3.org/2000/xmlns/";

/// The blanks of XML.
const BLANK: [char; 4] = [' ', '\t', '\n', '\r'];

/// Failure causes while parsing a request body.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WebdavBodyParseError {
    /// The body is not UTF-8.
    NotUtf8,
    /// The body is not one whole XML document.
    Malformed,
    /// The body nests elements deeper than the given depth.
    TooDeep(usize),
    /// The body declares more namespaces, or longer ones, than
    /// [`BODY_MAX_NAMESPACES`] and [`BODY_MAX_NAMESPACES_LEN`] allow.
    TooManyNamespaces,
    /// The body uses a namespace prefix it never declared.
    UnboundPrefix(String),
    /// The body is rooted at another element than the method takes.
    UnexpectedRoot(WebdavName),
    /// A required element is missing.
    Missing(&'static str),
    /// An element or attribute holds a value the RFC does not allow.
    Invalid {
        /// The element or attribute.
        element: &'static str,
        /// The value found.
        value: String,
    },
}

impl fmt::Display for WebdavBodyParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotUtf8 => f.write_str("WebDAV request body is not UTF-8"),
            Self::Malformed => f.write_str("WebDAV request body is not one whole XML document"),
            Self::TooDeep(depth) => {
                write!(f, "WebDAV request body nests elements deeper than {depth}")
            }
            Self::TooManyNamespaces => {
                f.write_str("WebDAV request body declares too many namespaces")
            }
            Self::UnboundPrefix(prefix) => {
                write!(f, "WebDAV request body uses the undeclared prefix {prefix}")
            }
            Self::UnexpectedRoot(name) => {
                let WebdavName { ns, local } = name;
                write!(f, "WebDAV request body is rooted at {{{ns}}}{local}")
            }
            Self::Missing(element) => {
                write!(f, "WebDAV request body misses the {element} element")
            }
            Self::Invalid { element, value } => {
                write!(f, "WebDAV request body holds an invalid {element}: {value}")
            }
        }
    }
}

impl core::error::Error for WebdavBodyParseError {}

/// The properties a `PROPFIND` or a `REPORT` asks for (RFC 4918 §14.20).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WebdavPropSelection {
    /// `DAV:allprop`, plus the properties its `DAV:include` names.
    AllProp(Vec<WebdavPropName>),
    /// `DAV:propname`: the names alone.
    PropName,
    /// `DAV:prop`: the named properties.
    Prop(Vec<WebdavPropName>),
}

/// A property element as a `PROPPATCH`, `MKCOL` or `MKCALENDAR` sets it.
///
/// A live property reads its [`text`](Self::text) or its
/// [`children`](Self::children); a dead one is stored as its
/// [`xml`](Self::xml) and served back verbatim.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WebdavPropElement {
    /// The property name.
    pub name: WebdavPropName,
    /// The text directly under the element, decoded, CDATA included.
    pub text: String,
    /// The whole element as sent, declaring every namespace it inherited.
    pub xml: String,
    /// The direct child elements.
    pub children: Vec<WebdavChildElement>,
}

/// A direct child of a [`WebdavPropElement`], such as a resource type or a
/// component.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WebdavChildElement {
    /// The element name.
    pub name: WebdavName,
    /// The `name` attribute, which carries a component type (RFC 4791
    /// §5.2.3).
    pub name_attr: Option<String>,
}

/// The `calendar-data` or `address-data` element of a `REPORT` property
/// list, which may narrow what the server returns (RFC 4791 §9.6, RFC 6352
/// §10.4).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WebdavDataRequest {
    /// The `content-type` attribute.
    pub content_type: Option<String>,
    /// The `version` attribute.
    pub version: Option<String>,
    /// The `C:expand` range of a `calendar-data` (RFC 4791 §9.6.5).
    pub expand: Option<CaldavTimeRange>,
    /// The whole element as sent, declaring every namespace it inherited.
    pub xml: String,
}

/// An element of a request body, its name resolved.
#[derive(Debug)]
pub(crate) struct XmlNode<'a> {
    /// Namespace URI, empty for no namespace.
    pub(crate) ns: Cow<'a, str>,
    /// Local name.
    pub(crate) local: &'a str,
    /// Raw attribute area.
    attrs: &'a str,
    /// Text directly under the element, decoded.
    pub(crate) text: String,
    /// Child elements.
    pub(crate) children: Vec<XmlNode<'a>>,
    /// Offset of the start tag.
    start: usize,
    /// Offset past the qualified name of the start tag.
    name_end: usize,
    /// Offset past the end tag.
    end: usize,
    /// Innermost namespace declaration in scope.
    scope: usize,
}

impl<'a> XmlNode<'a> {
    /// Whether the element is `local` in namespace `ns`.
    pub(crate) fn is(&self, ns: &str, local: &str) -> bool {
        self.local == local && self.ns == ns
    }

    /// Whether the element is `local` in the `DAV:` namespace.
    pub(crate) fn is_dav(&self, local: &str) -> bool {
        self.is(DAV.uri, local)
    }

    /// Whether the element is `local` in the CalDAV namespace.
    pub(crate) fn is_caldav(&self, local: &str) -> bool {
        self.is(CALDAV.uri, local)
    }

    /// Whether the element is `local` in the CardDAV namespace.
    pub(crate) fn is_carddav(&self, local: &str) -> bool {
        self.is(CARDDAV.uri, local)
    }

    /// The first child `local` in namespace `ns`.
    pub(crate) fn child(&self, ns: &str, local: &str) -> Option<&XmlNode<'a>> {
        self.children.iter().find(|child| child.is(ns, local))
    }

    /// The first child `local` in the `DAV:` namespace.
    pub(crate) fn dav(&self, local: &str) -> Option<&XmlNode<'a>> {
        self.child(DAV.uri, local)
    }

    /// The decoded value of the unprefixed attribute `name`.
    pub(crate) fn attr(&self, name: &str) -> Option<String> {
        attr(self.attrs, name).map(decode_attr)
    }

    /// The element name.
    pub(crate) fn name(&self) -> WebdavName {
        WebdavName {
            ns: self.ns.to_string(),
            local: self.local.to_string(),
        }
    }

    /// The element name, read as a property name.
    pub(crate) fn prop_name(&self) -> WebdavPropName {
        WebdavPropName::new(&self.ns, self.local)
    }

    /// The text, trimmed.
    pub(crate) fn trimmed(&self) -> &str {
        self.text.trim()
    }
}

/// A namespace declaration.
#[derive(Debug)]
struct XmlDecl<'a> {
    prefix: &'a str,
    uri: Cow<'a, str>,
    /// Start offset of the declaring element.
    owner: usize,
    /// The declaration it shadows the chain of.
    parent: usize,
    /// How many declarations its chain holds, itself included.
    count: usize,
    /// The length of the prefixes and URIs of its chain, itself included.
    len: usize,
}

/// A request body read into elements.
#[derive(Debug)]
pub(crate) struct XmlTree<'a> {
    body: &'a str,
    decls: Vec<XmlDecl<'a>>,
    pub(crate) root: XmlNode<'a>,
}

impl<'a> XmlTree<'a> {
    /// Fails unless the root is `local` in namespace `ns`.
    pub(crate) fn expect_root(&self, ns: &str, local: &str) -> Result<(), WebdavBodyParseError> {
        if self.root.is(ns, local) {
            return Ok(());
        }

        Err(WebdavBodyParseError::UnexpectedRoot(self.root.name()))
    }

    /// The element as sent, every namespace it inherited declared on it.
    pub(crate) fn raw(&self, node: &XmlNode<'_>) -> String {
        let mut out = String::with_capacity(node.end - node.start + 64);
        out.push_str(&self.body[node.start..node.name_end]);

        let mut seen: Vec<&str> = Vec::new();
        let mut i = node.scope;

        while i != NONE {
            let decl = &self.decls[i];
            i = decl.parent;

            if seen.contains(&decl.prefix) {
                continue;
            }
            seen.push(decl.prefix);

            if decl.owner == node.start {
                continue;
            }

            let uri = escape_attr(&decl.uri)
                .replace('\t', "&#9;")
                .replace('\n', "&#10;")
                .replace('\r', "&#13;");
            match decl.prefix {
                "" => out.push_str(&format!(" xmlns=\"{uri}\"")),
                prefix => out.push_str(&format!(" xmlns:{prefix}=\"{uri}\"")),
            }
        }

        out.push_str(&self.body[node.name_end..node.end]);
        out
    }

    /// The property selection under `node`: its `allprop`, `propname` or
    /// `prop` child.
    pub(crate) fn selection(&self, node: &XmlNode<'_>) -> Option<WebdavPropSelection> {
        node.children.iter().find_map(|child| {
            if child.is_dav("prop") {
                let names = child.children.iter().map(XmlNode::prop_name).collect();
                return Some(WebdavPropSelection::Prop(names));
            }

            if child.is_dav("propname") {
                return Some(WebdavPropSelection::PropName);
            }

            if child.is_dav("allprop") {
                let include = node
                    .dav("include")
                    .map(|include| include.children.iter().map(XmlNode::prop_name).collect())
                    .unwrap_or_default();
                return Some(WebdavPropSelection::AllProp(include));
            }

            None
        })
    }

    /// The `calendar-data` or `address-data` element of the `prop` under
    /// `node`.
    pub(crate) fn data_request(
        &self,
        node: &XmlNode<'_>,
    ) -> Result<Option<WebdavDataRequest>, WebdavBodyParseError> {
        let Some(data) = node.dav("prop").and_then(|prop| {
            prop.children
                .iter()
                .find(|child| child.is_caldav("calendar-data") || child.is_carddav("address-data"))
        }) else {
            return Ok(None);
        };

        if data.children.is_empty() && data.attrs.trim_ascii().is_empty() {
            return Ok(None);
        }

        let expand = match data.child(CALDAV.uri, "expand") {
            Some(expand) => Some(CaldavTimeRange::from_node(expand)?),
            None => None,
        };

        Ok(Some(WebdavDataRequest {
            content_type: data.attr("content-type"),
            version: data.attr("version"),
            expand,
            xml: self.raw(data),
        }))
    }

    /// The property elements under the `prop` of every `set` child of
    /// `node`.
    pub(crate) fn set_props(&self, node: &XmlNode<'_>) -> Vec<WebdavPropElement> {
        node.children
            .iter()
            .filter(|child| child.is_dav("set"))
            .flat_map(|set| &set.children)
            .filter(|prop| prop.is_dav("prop"))
            .flat_map(|prop| &prop.children)
            .map(|element| self.prop_element(element))
            .collect()
    }

    /// Reads `node` as a property element.
    pub(crate) fn prop_element(&self, node: &XmlNode<'_>) -> WebdavPropElement {
        let children = node
            .children
            .iter()
            .map(|child| WebdavChildElement {
                name: child.name(),
                name_attr: child.attr("name"),
            })
            .collect();

        WebdavPropElement {
            name: node.prop_name(),
            text: node.text.clone(),
            xml: self.raw(node),
            children,
        }
    }
}

/// Reads a request body into elements, [`None`] when it is empty or blank.
///
/// A body that is not well formed is refused, as RFC 4918 §8.2 asks: its
/// elements are given back as sent, and one would break every answer holding
/// it.
pub(crate) fn parse_tree(body: &[u8]) -> Result<Option<XmlTree<'_>>, WebdavBodyParseError> {
    let body = str::from_utf8(body).map_err(|_| WebdavBodyParseError::NotUtf8)?;
    if body.trim_ascii().is_empty() {
        return Ok(None);
    }

    if !body.chars().all(is_char) {
        return Err(WebdavBodyParseError::Malformed);
    }

    let base = body.as_ptr() as usize;
    let offset = |s: &str| s.as_ptr() as usize - base;

    let mut events = XmlScanner::new(body);
    let mut decls: Vec<XmlDecl> = Vec::new();
    let mut stack: Vec<XmlNode> = Vec::new();
    let mut root: Option<XmlNode> = None;
    let mut scope = NONE;

    loop {
        let from = events.offset();
        let Some(event) = events.next() else {
            break;
        };

        match event {
            XmlEvent::Start {
                prefix,
                local,
                attrs,
                empty,
            } => {
                if root.is_some() {
                    return Err(WebdavBodyParseError::Malformed);
                }

                if !is_name(local) || !(prefix.is_empty() || is_name(prefix)) {
                    return Err(WebdavBodyParseError::Malformed);
                }

                if stack.len() == BODY_MAX_DEPTH {
                    return Err(WebdavBodyParseError::TooDeep(BODY_MAX_DEPTH));
                }

                let name_end = offset(local) + local.len();
                let start = match body.as_bytes()[offset(local) - 1] {
                    b':' if prefix.is_empty() => return Err(WebdavBodyParseError::Malformed),
                    b':' => offset(local) - prefix.len() - 2,
                    _ => offset(local) - 1,
                };

                if !stack.is_empty() && !is_misc(&body[from..start]) {
                    return Err(WebdavBodyParseError::Malformed);
                }

                let mut names = Vec::new();
                let mut attrs_left = attrs;

                while let Some((attr_prefix, name, value)) = next_attr(&mut attrs_left)? {
                    let prefix = match (attr_prefix, name) {
                        ("", "xmlns") => "",
                        ("xmlns", prefix) => prefix,
                        _ => {
                            names.push((attr_prefix, name));
                            continue;
                        }
                    };

                    let uri = match value.contains(['&', '\t', '\n', '\r']) {
                        true => Cow::Owned(decode_attr(value)),
                        false => Cow::Borrowed(value),
                    };

                    let reserved = (prefix == "xml") != (uri == XML_NS) || uri == XMLNS_NS;
                    let unbinds = uri.is_empty() && !prefix.is_empty();
                    let mut owned = decls.iter().rev().take_while(|decl| decl.owner == start);
                    if reserved
                        || unbinds
                        || prefix == "xmlns"
                        || owned.any(|decl| decl.prefix == prefix)
                    {
                        return Err(WebdavBodyParseError::Malformed);
                    }

                    let (count, len) = decls
                        .get(scope)
                        .map_or((0, 0), |decl| (decl.count, decl.len));
                    let (count, len) = (count + 1, len + prefix.len() + uri.len());
                    if count > BODY_MAX_NAMESPACES || len > BODY_MAX_NAMESPACES_LEN {
                        return Err(WebdavBodyParseError::TooManyNamespaces);
                    }

                    decls.push(XmlDecl {
                        prefix,
                        uri,
                        owner: start,
                        parent: scope,
                        count,
                        len,
                    });
                    scope = decls.len() - 1;
                }

                let mut names = names
                    .into_iter()
                    .map(|(prefix, name)| match prefix {
                        "" => Ok(("", name)),
                        prefix => Ok((&**resolve(&decls, scope, prefix)?, name)),
                    })
                    .collect::<Result<Vec<_>, WebdavBodyParseError>>()?;
                names.sort_unstable();
                if names.windows(2).any(|pair| pair[0] == pair[1]) {
                    return Err(WebdavBodyParseError::Malformed);
                }

                let ns = resolve(&decls, scope, prefix)?.clone();
                let node = XmlNode {
                    ns,
                    local,
                    attrs,
                    text: String::new(),
                    children: Vec::new(),
                    start,
                    name_end,
                    end: events.offset(),
                    scope,
                };

                if !empty {
                    stack.push(node);
                    continue;
                }

                scope = stack.last().map_or(NONE, |parent| parent.scope);
                match stack.last_mut() {
                    Some(parent) => parent.children.push(node),
                    None => root = Some(node),
                }
            }
            XmlEvent::End(_) => {
                let tag = body[from..events.offset() - 1].trim_end_matches(BLANK);
                let closes = |open: &mut XmlNode<'_>| {
                    tag.strip_suffix(&body[open.start + 1..open.name_end])
                        .and_then(|tag| tag.strip_suffix("</"))
                        .is_some_and(is_misc)
                };
                let Some(mut node) = stack.pop_if(closes) else {
                    return Err(WebdavBodyParseError::Malformed);
                };

                node.end = events.offset();
                scope = stack.last().map_or(NONE, |parent| parent.scope);
                match stack.last_mut() {
                    Some(parent) => parent.children.push(node),
                    None => root = Some(node),
                }
            }
            XmlEvent::Text { raw, clean } => match stack.last_mut() {
                Some(_)
                    if raw.contains("]]>")
                        || !is_misc(&body[from..offset(raw)])
                        || !references(&raw[clean..]) =>
                {
                    return Err(WebdavBodyParseError::Malformed);
                }
                Some(open) => decode_text(raw, clean, &mut open.text),
                None if raw.trim_ascii().is_empty() => {}
                None => return Err(WebdavBodyParseError::Malformed),
            },
            XmlEvent::Cdata(raw) => match stack.last_mut() {
                Some(open) if is_misc(&body[from..offset(raw) - "<![CDATA[".len()]) => {
                    open.text.push_str(raw)
                }
                _ => return Err(WebdavBodyParseError::Malformed),
            },
        }
    }

    match root {
        Some(root) if events.is_done() => Ok(Some(XmlTree { body, decls, root })),
        _ => Err(WebdavBodyParseError::Malformed),
    }
}

/// Whether `name` can be a prefix or a local name: an XML 1.0 `Name` holding
/// no colon.
fn is_name(name: &str) -> bool {
    let start = |c: char| {
        matches!(c, 'A'..='Z' | '_' | 'a'..='z' | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}'
            | '\u{F8}'..='\u{2FF}' | '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}'
            | '\u{200C}'..='\u{200D}' | '\u{2070}'..='\u{218F}' | '\u{2C00}'..='\u{2FEF}'
            | '\u{3001}'..='\u{D7FF}' | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}'
            | '\u{10000}'..='\u{EFFFF}')
    };
    let rest = |c: char| {
        start(c)
            || matches!(c, '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}'
                | '\u{203F}'..='\u{2040}')
    };

    name.starts_with(start) && name.chars().all(rest)
}

/// Takes the next attribute of a raw attribute area: its prefix, its local
/// name and its raw value, [`None`] once only blanks are left.
fn next_attr<'a>(
    area: &mut &'a str,
) -> Result<Option<(&'a str, &'a str, &'a str)>, WebdavBodyParseError> {
    let rest = area.trim_start_matches(BLANK);
    if rest.is_empty() {
        return Ok(None);
    }

    let read = || {
        let (name, value) = rest.split_once('=')?;
        let name = name.trim_end_matches(BLANK);
        let value = value.trim_start_matches(BLANK);
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, tail) = value[1..].split_once(quote)?;
        let (prefix, local) = name.split_once(':').unwrap_or(("", name));
        let named = is_name(local) && (local.len() == name.len() || is_name(prefix));
        let valued = !value.contains('<') && references(value);
        (named && valued).then_some((prefix, local, value, tail))
    };

    match read() {
        Some((prefix, local, value, tail)) if rest.len() < area.len() => {
            *area = tail;
            Ok(Some((prefix, local, value)))
        }
        _ => Err(WebdavBodyParseError::Malformed),
    }
}

/// Whether every `&` of `raw` opens a reference needing no DTD, to a
/// character XML allows.
fn references(raw: &str) -> bool {
    raw.split('&').skip(1).all(|rest| {
        let Some((name, _)) = rest.split_once(';') else {
            return false;
        };

        let Some(code) = name.strip_prefix('#') else {
            return matches!(name, "amp" | "lt" | "gt" | "quot" | "apos");
        };

        let (digits, radix) = match code.strip_prefix('x') {
            Some(digits) => (digits, 16),
            None => (code, 10),
        };
        digits.chars().all(|c| c.is_digit(radix))
            && u32::from_str_radix(digits, radix)
                .ok()
                .and_then(char::from_u32)
                .is_some_and(is_char)
    })
}

/// Whether what a scan skipped inside the root is well formed: comments and
/// processing instructions, no DOCTYPE.
fn is_misc(mut skipped: &str) -> bool {
    while !skipped.is_empty() {
        let comment = skipped
            .strip_prefix("<!--")
            .and_then(|rest| rest.split_once("--"));
        if let Some((_, rest)) = comment {
            let Some(rest) = rest.strip_prefix('>') else {
                return false;
            };
            skipped = rest;
            continue;
        }

        let instruction = skipped
            .strip_prefix("<?")
            .and_then(|rest| rest.split_once("?>"));
        let Some((instruction, rest)) = instruction else {
            return false;
        };
        let target = instruction.split(BLANK).next().unwrap_or_default();
        if !is_name(target) || target.eq_ignore_ascii_case("xml") {
            return false;
        }
        skipped = rest;
    }

    true
}

/// Resolves `prefix` against the declarations in scope.
fn resolve<'d, 'a>(
    decls: &'d [XmlDecl<'a>],
    mut scope: usize,
    prefix: &str,
) -> Result<&'d Cow<'a, str>, WebdavBodyParseError> {
    while scope != NONE {
        let decl = &decls[scope];
        if decl.prefix == prefix {
            return Ok(&decl.uri);
        }
        scope = decl.parent;
    }

    match prefix {
        "" => Ok(&Cow::Borrowed("")),
        "xml" => Ok(&Cow::Borrowed(XML_NS)),
        prefix => Err(WebdavBodyParseError::UnboundPrefix(prefix.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use crate::server::body::*;

    fn tree(xml: &str) -> XmlTree<'_> {
        parse_tree(xml.as_bytes()).unwrap().unwrap()
    }

    /// Every declaration in scope is written on every element kept, so a
    /// small body would otherwise make a large answer.
    #[test]
    fn a_body_declaring_too_many_namespaces_is_refused() {
        let decls =
            |n: usize| -> String { (0..n).map(|i| format!(" xmlns:p{i}='urn:{i}'")).collect() };

        let xml = format!("<D:a xmlns:D='DAV:'{}><D:b/></D:a>", decls(63));
        assert!(parse_tree(xml.as_bytes()).is_ok());

        let long = "u".repeat(5000);
        for xml in [
            format!("<D:a xmlns:D='DAV:'{}/>", decls(64)),
            format!("<D:a xmlns:D='DAV:'{}><D:b{}/></D:a>", decls(40), decls(40)),
            format!("<D:a xmlns:D='DAV:' xmlns:p='{long}'/>"),
        ] {
            assert!(parse_tree(xml.as_bytes()).is_err());
        }
    }

    /// An element is given back as sent: one that is not well formed would
    /// break every answer holding it, for everyone.
    #[test]
    fn a_body_that_is_not_well_formed_is_refused() {
        for kept in [
            "&boom;",
            "&#1;",
            "&#xD800;",
            "&#+65;",
            "&amp",
            "a\u{1}b",
            "a\u{FFFE}b",
            "a]]>b",
            "<p a='1' a='2'/>",
            "<p a='<'/>",
            "<p a='&boom;'/>",
            "<p a/>",
            "<p a=1/>",
            "<p a='1'b='2'/>",
            "<p q:a='1'/>",
            "<p xmlns:q='u' xmlns:r='u' q:a='1' r:a='2'/>",
            "<p xmlns:q=''/>",
            "<p xmlns:xml='u'/>",
            "<1p/>",
            "<:p/>",
            "<p,q/>",
            "<D:p></p>",
            "<!-- a -- b -->",
            "<!-- a --->",
            "<?xml version='1.0'?>",
            "<!DOCTYPE p>",
        ] {
            for xml in [
                format!("<D:a xmlns:D='DAV:'>{kept}</D:a>"),
                format!("<D:a xmlns:D='DAV:'>{kept}<D:b/></D:a>"),
                format!("<D:a xmlns:D='DAV:'>{kept}<![CDATA[c]]></D:a>"),
            ] {
                assert!(parse_tree(xml.as_bytes()).is_err(), "{xml:?}");
            }
        }
    }

    #[test]
    fn a_well_formed_body_is_read_whatever_it_holds() {
        let xml = "<?xml version=\"1.0\"?>\r\n<!-- a --><D:a xmlns:D='DAV:' xml:lang='fr' D:x = \"&#233;&quot;\" x='>' ><!-- b - c --><?php d ?>&#x41;&lt;\u{e9}\u{1F600}<![CDATA[<&]]><!----><D:b.1-c\u{b7} /></D:a >\n";
        let tree = tree(xml);
        assert_eq!(tree.root.text, "A<\u{e9}\u{1F600}<&");
        assert_eq!(tree.root.children[0].local, "b.1-c\u{b7}");
    }

    #[test]
    fn names_resolve_by_namespace_not_prefix() {
        let xml = "<x:a xmlns:x='DAV:' xmlns='urn:d'><b/><y:c xmlns:y='DAV:'/></x:a>";
        let tree = tree(xml);
        assert!(tree.root.is_dav("a"));
        assert!(tree.root.children[0].is("urn:d", "b"));
        assert!(tree.root.children[1].is_dav("c"));
    }

    #[test]
    fn raw_elements_carry_their_inherited_namespaces() {
        let xml = "<D:a xmlns:D=\"DAV:\" xmlns:Z=\"urn:z&amp;\"><D:b>\
                   <Z:c xmlns:D=\"urn:shadow\">t<D:d/></Z:c></D:b></D:a>";
        let first = tree(xml);
        let c = &first.root.children[0].children[0];
        assert_eq!(
            first.raw(c),
            "<Z:c xmlns:Z=\"urn:z&amp;\" xmlns:D=\"urn:shadow\">t<D:d/></Z:c>"
        );
        assert!(c.children[0].is("urn:shadow", "d"));

        let other = tree("<a xmlns='urn:d'><b>t</b></a>");
        let b = &other.root.children[0];
        assert_eq!(other.raw(b), "<b xmlns=\"urn:d\">t</b>");
    }

    #[test]
    fn broken_bodies_fail() {
        let fails = |xml: &str| parse_tree(xml.as_bytes()).unwrap_err();
        assert_eq!(fails("<a><b></a>"), WebdavBodyParseError::Malformed);
        assert_eq!(fails("<a/><b/>"), WebdavBodyParseError::Malformed);
        assert_eq!(fails("<a/>tail"), WebdavBodyParseError::Malformed);
        assert_eq!(fails("<a xmlns:p<q='u'/>"), WebdavBodyParseError::Malformed);
        assert_eq!(fails("<a\u{c}/>"), WebdavBodyParseError::Malformed);
        assert_eq!(fails("<a:b:c/>"), WebdavBodyParseError::Malformed);
        assert_eq!(fails("<a>"), WebdavBodyParseError::Malformed);
        assert_eq!(
            fails("<p:a/>"),
            WebdavBodyParseError::UnboundPrefix("p".into())
        );
        assert_eq!(
            parse_tree(b"<a>\xff</a>").unwrap_err(),
            WebdavBodyParseError::NotUtf8
        );

        let deep = "<a>".repeat(BODY_MAX_DEPTH + 1);
        assert_eq!(fails(&deep), WebdavBodyParseError::TooDeep(BODY_MAX_DEPTH));
        assert!(parse_tree(b" \r\n").unwrap().is_none());
    }
}
