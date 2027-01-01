//! The turn of a site that was removed, or whose language only a newer version knows.

use super::{Run, STOPPED, Turn, leave_out, refusal};
use crate::models::{Server, ServerTuningSite, Site, TunedState, TuningState};

const REMOVED: &str = "The site was removed.";
const UNREADABLE: &str = "Sokmo cannot read its language, so its address stayed. Update Sokmo to change it.";

/// [`refusal`], and a site whose language only a newer version knows holds back the whole server.
pub async fn refusal_now(server: &Server) -> laravel::Result<Option<String>> {
    if let Some(reason) = refusal(server) {
        return Ok(Some(reason));
    }
    let unread = server.sites().filter(!Site::known_runtime()).exists().await?;
    Ok(unread.then(|| {
        "Sokmo cannot read the language of a site on this server. Update Sokmo before changing database addresses."
            .into()
    }))
}

impl Run {
    pub(super) async fn without_site(&self, row: &mut ServerTuningSite) -> laravel::Result<Turn> {
        let exists = row.site_id.is_some();
        if row.state == TunedState::Waiting {
            leave_out(row, if exists { UNREADABLE } else { REMOVED }).await?;
            return Ok(Turn::Next);
        }
        if exists {
            let name = &row.name;
            let address = match row.write_tried {
                true => "Its database address may have changed.",
                false => "This run left its database address alone.",
            };
            return Ok(Turn::Wait(format!(
                "Sokmo cannot read the language of {name}. {address} Update Sokmo to continue."
            )));
        }
        let reason = row.reason.clone().unwrap_or_else(|| STOPPED.into());
        leave_out(row, &format!("{reason} {REMOVED}")).await?;
        let error = format!("{} was removed while Sokmo changed its address.", row.name);
        self.finish(TuningState::Stopped, Some(error)).await?;
        Ok(Turn::Over)
    }
}
