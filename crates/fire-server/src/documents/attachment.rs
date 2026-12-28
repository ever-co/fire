// SPDX-License-Identifier: Apache-2.0
//! The attachment to a controller as the local API serves it (spec F19, D-F19-8).
//!
//! The public view: the attachment without its token's digest, the policy in force with each
//! part's source, and where the extra listener stands. Read from the files on each request, so
//! that what a one-shot `fire attach` wrote is what the server says.

use fire_state::StateDir;
use fire_types::{AttachmentView, Config};

use crate::error::ApiError;
use crate::route::Reader;
use crate::view::ReadView;

/// The view of the root's attachment: `attached: false` with the policy in force when there is
/// none.
pub fn view(view: &ReadView) -> Result<AttachmentView, ApiError> {
    let dir = StateDir::new(view.root());
    let config: Config = dir
        .read_json(&fire_state::RelPath::new(
            fire_state::layout::files::CONFIG,
        )?)?
        .unwrap_or_default();
    let attachment = fire_state::attachment::read(&dir)?;
    let listener = view.listen_extra();
    Ok(AttachmentView::of(
        &config,
        attachment.as_ref(),
        listener.as_ref(),
    ))
}

/// `GET /fire/v1/attachment`.
pub(crate) struct AttachmentReader;

impl Reader for AttachmentReader {
    type Document = AttachmentView;

    fn read(&self, read: &ReadView) -> Result<AttachmentView, ApiError> {
        view(read)
    }
}
