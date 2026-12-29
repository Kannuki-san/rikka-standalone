use rikka_mcp::Client;
use serde_json::json;

use crate::catalog::{DOCUMENTS, POINTED, exposed};
use crate::documents::Documents;

/// A connection to one app's tools.
#[derive(Clone, Debug)]
pub struct AppLink(Client);

impl AppLink {
    pub(crate) fn new(client: Client) -> AppLink {
        AppLink(client)
    }

    pub(crate) fn client(&self) -> &Client {
        &self.0
    }

    /// What the windows of the app with this `kit` have open.
    pub async fn documents(&self, kit: &str) -> Result<Documents, String> {
        let told = self
            .0
            .call_tool(exposed(kit, DOCUMENTS), json!({}))
            .await
            .map_err(|failure| failure.to_string())?
            .into_reply()?;
        serde_json::from_str(told.text()).map_err(|error| error.to_string())
    }

    /// Waits for the next place the person points at in a window of the app with this `kit`.
    pub async fn pointed(&self, kit: &str) -> Result<String, String> {
        let told = self
            .0
            .call_tool(exposed(kit, POINTED), json!({}))
            .await
            .map_err(|failure| failure.to_string())?
            .into_reply()?;
        Ok(told.text().to_owned())
    }

    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.0.is_closed()
    }
}
