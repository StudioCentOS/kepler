//! Kepler's own plugins: a part of Kepler that is off until somebody installs it from the Market.
//!
//! A plugin is a card of the catalogue, a row of `store_plugins` for each organization that installed
//! it, and code compiled in. Its routes answer only while that row is there and turned on, and its page
//! takes a line of the sidebar only then. A new one needs an entry here, its card, and its routes.

use sqlx::PgPool;
use uuid::Uuid;

use crate::error::ApiError;

pub struct OwnPlugin {
    pub slug: &'static str,
    pub name: &'static str,
}

/// Machines on Google Cloud, with or without a GPU, and the state of the machine Kepler runs on.
pub const CLOUD: OwnPlugin = OwnPlugin {
    slug: "kepler-cloud",
    name: "Cloud",
};

/// A hidden browser for the agents, on the sites a person listed.
pub const BROWSER: OwnPlugin = OwnPlugin {
    slug: "kepler-browser",
    name: "Browser",
};

pub const OWN: &[&OwnPlugin] = &[&CLOUD, &BROWSER];

pub fn is_own(slug: &str) -> bool {
    OWN.iter().any(|plugin| plugin.slug == slug)
}

/// Refuses while the organization has not installed the plugin, or has turned it off.
pub async fn require(
    db: &PgPool,
    organization_id: Uuid,
    plugin: &OwnPlugin,
) -> Result<(), ApiError> {
    let on: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM store_plugins \
         WHERE organization_id = $1 AND slug = $2 AND enabled)",
    )
    .bind(organization_id)
    .bind(plugin.slug)
    .fetch_one(db)
    .await
    .map_err(ApiError::internal)?;
    if on {
        Ok(())
    } else {
        Err(ApiError::plugin_off(plugin.name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store_core::{catalog::CURATED_PLUGIN_CATALOG, connected::missing_in};

    #[test]
    fn every_plugin_of_ours_has_a_card_that_can_be_installed() {
        for plugin in OWN {
            let card = CURATED_PLUGIN_CATALOG
                .iter()
                .find(|item| item.slug == plugin.slug)
                .unwrap_or_else(|| panic!("{} has no card", plugin.slug));
            assert_eq!(card.ecosystem, Some("kepler"));
            assert_eq!(missing_in(card), None);
        }
        let cards = CURATED_PLUGIN_CATALOG
            .iter()
            .filter(|item| item.ecosystem == Some("kepler"));
        assert_eq!(
            cards.count(),
            OWN.len(),
            "a card of ours has no code behind it"
        );
    }
}
