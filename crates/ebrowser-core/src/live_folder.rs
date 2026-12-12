//! Live folders: folders that fill themselves from a service (Cra's `LiveFolderModel.swift`).
//! Shape follows Arc's AutomaticLiveFolderData.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::codec::{Timestamp, lenient};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LiveFolderSource {
    Github,
    Gitlab,
    Plugin,
}

impl LiveFolderSource {
    pub fn title(self) -> &'static str {
        match self {
            LiveFolderSource::Github => "GitHub",
            LiveFolderSource::Gitlab => "GitLab",
            LiveFolderSource::Plugin => "Live Folder",
        }
    }
}

/// Which pull requests a GitHub folder shows. `attributes` is Arc's bit mask (7 = all three).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubLiveFilter {
    pub attributes: u32,
    /// "owner/name" of repositories switched off in the folder's menu.
    pub hidden_repositories: Vec<String>,
}

impl GitHubLiveFilter {
    /// author:@me
    pub const AUTHORED: u32 = 1;
    /// user-review-requested:@me
    pub const REVIEW_REQUESTS: u32 = 2;
    /// review-requested:@me, teams included
    pub const TEAM_REVIEW_REQUESTS: u32 = 4;
    /// GitLab only: merge requests assigned to you.
    pub const ASSIGNED: u32 = 8;
    pub const ALL: u32 = 7;

    pub fn is_repository_hidden(&self, repository: &str) -> bool {
        self.hidden_repositories.iter().any(|r| r.eq_ignore_ascii_case(repository))
    }

    pub fn set_repository(&mut self, repository: &str, hidden: bool) {
        self.hidden_repositories.retain(|r| !r.eq_ignore_ascii_case(repository));
        if hidden {
            self.hidden_repositories.push(repository.to_string());
        }
    }
}

impl Default for GitHubLiveFilter {
    fn default() -> Self {
        GitHubLiveFilter { attributes: Self::ALL, hidden_repositories: Vec::new() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LiveFolderError {
    NotSignedIn,
    RateLimited,
    UnexpectedPage,
    Network,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveFolderData {
    /// A plugin's configuration. Kept as it was read until the plugin model is ported
    /// (Cra's `LiveFolderPluginConfiguration`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugin: Option<Value>,
    pub source: LiveFolderSource,
    /// GitLab: the instance's base URL.
    #[serde(skip_serializing_if = "Option::is_none", rename = "serverURL")]
    pub server_url: Option<String>,
    pub filter: GitHubLiveFilter,
    /// Items closed out of the folder; they don't come back.
    pub hidden_items: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_fetch: Option<Timestamp>,
    /// Seconds; nil uses the default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_interval: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<LiveFolderError>,
    /// Organizations that want a SAML sign-in first (Arc: needsSSO).
    pub sso_organizations: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enterprise: Option<String>,
}

impl Default for LiveFolderData {
    fn default() -> Self {
        LiveFolderData {
            plugin: None,
            source: LiveFolderSource::Github,
            server_url: None,
            filter: GitHubLiveFilter::default(),
            hidden_items: Vec::new(),
            last_fetch: None,
            refresh_interval: None,
            last_error: None,
            sso_organizations: Vec::new(),
            enterprise: None,
        }
    }
}

impl LiveFolderData {
    pub fn effective_refresh_interval(&self, default: f64) -> f64 {
        match self.refresh_interval {
            Some(s) if s.is_finite() && s > 0.0 => s,
            _ => default,
        }
    }
}

impl<'de> Deserialize<'de> for LiveFolderData {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Raw {
            #[serde(default)]
            plugin: Option<Value>,
            source: Option<String>,
            #[serde(rename = "serverURL")]
            server_url: Option<String>,
            filter: Option<GitHubLiveFilter>,
            hidden_items: Option<Vec<String>>,
            last_fetch: Option<Timestamp>,
            refresh_interval: Option<f64>,
            #[serde(default)]
            last_error: Option<Value>,
            sso_organizations: Option<Vec<String>>,
            enterprise: Option<String>,
        }
        let r = Raw::deserialize(d)?;
        Ok(LiveFolderData {
            plugin: r.plugin.filter(|v| v.is_object()),
            // A source this app doesn't know reads as a plugin folder rather than failing the file.
            source: match r.source.as_deref() {
                None | Some("github") => LiveFolderSource::Github,
                Some("gitlab") => LiveFolderSource::Gitlab,
                Some(_) => LiveFolderSource::Plugin,
            },
            server_url: r.server_url,
            filter: r.filter.unwrap_or_default(),
            hidden_items: r.hidden_items.unwrap_or_default(),
            last_fetch: r.last_fetch,
            refresh_interval: r.refresh_interval,
            last_error: lenient(r.last_error),
            sso_organizations: r.sso_organizations.unwrap_or_default(),
            enterprise: r.enterprise,
        })
    }
}
