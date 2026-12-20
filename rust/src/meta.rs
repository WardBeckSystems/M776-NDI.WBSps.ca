// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The identity metadata of each NDI (Network Device Interface) sender: the XML (eXtensible Markup Language) that each receiver gets when it connects, and its parse.
//!
//! Why a separate file: the identity is one job, apart from the binding (ndi.rs) and the threads (transmitters.rs, receivers.rs).
//! transmitters.rs gives `sender_elements` to each new sender (NDIlib_send_add_connection_metadata). receivers.rs gives each
//! metadata frame that its receiver gets to `parse` (NDI.WBSps.ca#5).
//!
//! Each sender sends three elements:
//! - `<ndi_product .../>`: the maker, the product, the version and the serial (the IS-04 device id of the NDI module).
//! - `<ndi_capabilities web_control="http://%IP%:<port>/#ndi"/>`: NDI Studio Monitor shows this link. The receiver
//!   puts the sender's IP (Internet Protocol) address in place of %IP%.
//! - `<wbs_ndi device_id="<IS-04 device id>" tx="<n>"/>`: the Ward-Beck element. A Tap that receives the sender
//!   finds its own transmitter by this id, not by its name (COMS.WBSps.ca#2).

/// Gives the IS-04 device id of this Tap's NDI module. It is the id that NMOS (Networked Media Open Specifications)
/// IS-12, SNMP (Simple Network Management Protocol) and Ember+ give.
///
/// Why: the sender's metadata names its device with this id, so that a receiver can find the device in NMOS, and a
/// receiver on this Tap can tell that a source is its own transmitter.
pub(crate) fn device_id() -> String {
    wbs_nmos_model::device_id(&wbs_sdp::host_name(), "ndi")
}

/// Changes the five XML special characters in `text` into entities.
///
/// Why: the transmitter's name is user text, and it goes into an XML attribute.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// Gives the connection metadata of transmitter `number` (1 … 4), named `name`, one XML element for each frame.
///
/// Why: transmitters.rs adds each element to a new sender. The SDK (Software Development Kit) sends them to each receiver when
/// it connects.
pub(crate) fn sender_elements(number: usize, name: &str) -> Vec<String> {
    let id = device_id();
    vec![
        format!(
            r#"<ndi_product long_name="Ward-Beck Audio Tap NDI TX {number} ({})" short_name="WBS NDI TX {number}" manufacturer="Ward-Beck Systems" version="{}" model_name="NDI.WBSps.ca" session="default" serial="{id}"/>"#,
            escape(name),
            env!("CARGO_PKG_VERSION")
        ),
        format!(r#"<ndi_capabilities web_control="http://%IP%:{}/#ndi"/>"#, wbs_common::port()),
        format!(r#"<wbs_ndi device_id="{id}" tx="{number}"/>"#),
    ]
}

/// Gives the value of attribute `key` in the first element `<tag ...>` of `xml` (None: no such element or attribute).
///
/// Why: `parse` reads two attributes of one element. The metadata is small, so no XML library is needed.
fn attribute(xml: &str, tag: &str, key: &str) -> Option<String> {
    let start = xml.find(&format!("<{tag} "))?;
    let element = &xml[start..start + xml[start..].find('>')?];
    let at = element.find(&format!(" {key}=\""))? + key.len() + 3;
    Some(element[at..at + element[at..].find('"')?].to_string())
}

/// The Ward-Beck identity of a sender: the IS-04 device id of its NDI module, and its slot.
///
/// Why: receivers.rs keeps the identity of the sender that its receiver takes; plugin.rs compares it with `device_id`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SenderId {
    pub device_id: String,
    /// The transmitter's slot, 1 … 4.
    pub transmitter: usize,
}

/// Gives the Ward-Beck identity in one metadata frame (None: the frame has no `<wbs_ndi>` element, as from a sender
/// of another maker).
///
/// Why: receivers.rs calls this for each metadata frame that its receiver gets.
pub(crate) fn parse(xml: &str) -> Option<SenderId> {
    let device_id = attribute(xml, "wbs_ndi", "device_id").filter(|id| !id.is_empty())?;
    let transmitter = attribute(xml, "wbs_ndi", "tx")?.parse().ok().filter(|slot| (1..=crate::SLOTS).contains(slot))?;
    Some(SenderId { device_id, transmitter })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks that the elements carry the device id, the web control link and an escaped name, and that `parse`
    /// reads the identity back.
    #[test]
    fn elements_carry_the_identity() {
        let elements = sender_elements(3, "A&B <\"1\">");
        assert_eq!(elements.len(), 3);
        let id = device_id();
        assert!(elements[0].contains(&format!(r#"serial="{id}""#)), "{}", elements[0]);
        assert!(elements[0].contains("(A&amp;B &lt;&quot;1&quot;&gt;)"), "{}", elements[0]);
        assert_eq!(elements[1], format!(r#"<ndi_capabilities web_control="http://%IP%:{}/#ndi"/>"#, wbs_common::port()));
        assert_eq!(parse(&elements[2]), Some(SenderId { device_id: id, transmitter: 3 }));
        assert_eq!(parse(&elements[0]), None, "ndi_product is not the Ward-Beck element");
    }

    /// Checks that a frame of another maker, a bad slot or an empty id gives no identity.
    #[test]
    fn other_frames_give_none() {
        assert_eq!(parse(r#"<ndi_capabilities web_control="http://%IP%/"/>"#), None);
        assert_eq!(parse(r#"<wbs_ndi device_id="x" tx="9"/>"#), None);
        assert_eq!(parse(r#"<wbs_ndi device_id="" tx="1"/>"#), None);
        assert_eq!(parse(r#"<wbs_ndi tx="1" device_id="abc"/>"#), Some(SenderId { device_id: "abc".into(), transmitter: 1 }));
    }
}
