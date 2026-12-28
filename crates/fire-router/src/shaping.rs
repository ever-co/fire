// SPDX-License-Identifier: Apache-2.0
//! What the adapter asks of an engine's answer (spec F11, D-F11-44, D-F11-45, D-F11-92): its
//! members moved by `response_map`, the client's format filled from it, or an image's bytes
//! handed as `b64_json`. Anything else crosses as it came.

use fire_net::loopback::AnswerHead;
use fire_types::Timestamp;
use fire_types::endpoint::RefusalReason;
use fire_types::service::ResponseFill;

use crate::fill;
use crate::forward::Shape;
use crate::rewrite::{self, Node, Path};

/// The shape of one request's answer.
pub(crate) struct Shaper {
    /// Under `rewrite`: the members moved, the engine's name to the public shape's.
    pub(crate) response_map: Vec<(Path, Path)>,
    /// The timed text the client asked for and the adapter fills.
    pub(crate) timed: Option<ResponseFill>,
    /// Whether an image the engine answers with as its bytes is handed as `b64_json`.
    pub(crate) image_b64: bool,
}

impl Shaper {
    /// Whether this shape does anything at all.
    pub(crate) fn is_needed(&self) -> bool {
        !self.response_map.is_empty() || self.timed.is_some() || self.image_b64
    }
}

/// The media type's essence, without its parameters, in lower case.
fn essence(head: &AnswerHead) -> String {
    head.content_type
        .as_deref()
        .and_then(|kind| kind.split(';').next())
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

fn is_json(head: &AnswerHead) -> bool {
    let kind = essence(head);
    kind == "application/json" || kind.ends_with("+json")
}

impl Shape for Shaper {
    fn whole(&self, head: &AnswerHead) -> bool {
        let json = is_json(head);
        (json && (self.timed.is_some() || !self.response_map.is_empty()))
            || (self.image_b64 && essence(head).starts_with("image/"))
    }

    fn build(&self, head: &AnswerHead, body: &[u8]) -> Result<(String, Vec<u8>), RefusalReason> {
        if !is_json(head) {
            // An image's own bytes, handed as the public shape's `data[]`.
            let created = i64::try_from(Timestamp::now().unix_millis() / 1000).unwrap_or(0);
            let filled = fill::image_as_b64_json(body, created);
            return Ok((filled.content_type.to_owned(), filled.body));
        }
        let mut tree = rewrite::parse(body).map_err(|_| RefusalReason::UpstreamInvalid)?;
        rewrite::apply(&mut tree, &self.response_map);
        match self.timed {
            Some(timed) => {
                let filled = fill::build(timed, &tree)?;
                Ok((filled.content_type.to_owned(), filled.body))
            }
            None => Ok((
                head.content_type.clone().unwrap_or_default(),
                tree.text().into_bytes(),
            )),
        }
    }

    fn events(&self) -> bool {
        !self.response_map.is_empty()
    }

    fn event(&self, data: &[u8]) -> Option<Vec<u8>> {
        let mut tree = rewrite::parse(data).ok()?;
        if !matches!(tree, Node::Object { .. }) {
            return None;
        }
        rewrite::apply(&mut tree, &self.response_map);
        Some(tree.text().into_bytes())
    }
}
