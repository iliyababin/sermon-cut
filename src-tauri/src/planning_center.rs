//! Planning Center Services: signing in, and finding the service a
//! recording was made at, with what its plan says about the sermon.
//!
//! The app is a public OAuth client (no secret: PKCE instead). Planning
//! Center only accepts the one registered redirect, so the sign-in listens
//! on a fixed port. Its API is JSON:API; every request names the app in
//! `User-Agent`, which Planning Center requires.
//!
//! Times: `plan_times.starts_at`/`ends_at` are real UTC instants and are
//! what recordings are matched against. `plans.sort_date` is the church's
//! local time labelled as UTC, so it's never used.

use crate::state::{AppState, PlanningCenterAuth};
use chrono::{DateTime, Duration as ChronoDuration, FixedOffset, Utc};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

type AppStateHandle = Arc<tokio::sync::Mutex<AppState>>;

/// The app's registration at Planning Center (public: it has no secret).
pub const CLIENT_ID: &str = "d77fc88a1039963102235c25e2832ceaaa22842ab93c70b44321347bcffeea04";
/// The redirect Planning Center has registered: this port, this path.
pub const REDIRECT_PORT: u16 = 47819;
const REDIRECT_PATH: &str = "/callback";
const API_BASE: &str = "https://api.planningcenteronline.com";
const SCOPE: &str = "services";
pub const USER_AGENT: &str = concat!("Sermon Cut/", env!("CARGO_PKG_VERSION"), " (desktop app; sermon video uploads)");

/// Where Planning Center is; tests use a local mock.
#[derive(Debug, Clone)]
pub struct Endpoints {
    pub base: String,
}

impl Endpoints {
    pub fn pco() -> Self {
        Endpoints { base: API_BASE.into() }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base.trim_end_matches('/'), path)
    }
}

/// The plan as people open it in Planning Center.
fn plan_url(plan_id: &str) -> String {
    format!("https://services.planningcenteronline.com/plans/{}", plan_id)
}

pub const SIGN_IN_EXPIRED: &str = "The Planning Center sign-in has expired. Sign in again in Settings.";
const NOT_SIGNED_IN: &str = "Sign in to Planning Center in Settings first.";
pub const ACCOUNT_CHANGED: &str = "The Planning Center account changed while Sermon Cut was renewing the sign-in. Try again.";

/// What went wrong talking to Planning Center. Never carries a response
/// body (docs/INVARIANTS.md): a status, a reason code, our own words.
#[derive(Debug, Clone, PartialEq)]
pub enum PcoError {
    NotSignedIn,
    /// The refresh token was refused (`invalid_grant`): sign in again.
    Expired,
    AccountChanged,
    /// No answer: offline, DNS, a timeout.
    Network(String),
    Http { status: u16, retry_after: Option<Duration> },
    /// An answer that wasn't what the API documents.
    BadReply(String),
}

impl std::fmt::Display for PcoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PcoError::NotSignedIn => f.write_str("not signed in"),
            PcoError::Expired => f.write_str("sign-in expired (invalid_grant)"),
            PcoError::AccountChanged => f.write_str("account changed"),
            PcoError::Network(e) => write!(f, "network: {}", crate::logging::hosts_only(e)),
            PcoError::Http { status, retry_after } => write!(
                f,
                "HTTP {}{}",
                status,
                retry_after.map(|d| format!(", retry after {}s", d.as_secs())).unwrap_or_default()
            ),
            PcoError::BadReply(e) => write!(f, "unexpected reply: {}", e),
        }
    }
}

impl PcoError {
    /// What the volunteer sees.
    pub fn user_message(&self) -> String {
        match self {
            PcoError::NotSignedIn => NOT_SIGNED_IN.into(),
            PcoError::Expired => SIGN_IN_EXPIRED.into(),
            PcoError::AccountChanged => ACCOUNT_CHANGED.into(),
            PcoError::Network(_) => "Couldn't reach Planning Center. Check the internet connection and try again.".into(),
            PcoError::Http { status: 429, .. } => "Planning Center is busy. Try again in a minute.".into(),
            PcoError::Http { status, .. } if *status == 401 || *status == 403 => {
                "Planning Center refused the request. Sign in again in Settings, with an account that can see Services.".into()
            }
            PcoError::Http { status, .. } => format!("Planning Center returned an error ({}). Try again later.", status),
            PcoError::BadReply(_) => "Planning Center sent an answer Sermon Cut didn't understand. Try again later.".into(),
        }
    }
}

/// The one HTTP client for Planning Center: names the app, gives up on a
/// request after 30 seconds, follows no redirects.
fn client() -> reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .user_agent(USER_AGENT)
                .connect_timeout(Duration::from_secs(15))
                .timeout(Duration::from_secs(30))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap_or_else(|_| reqwest::Client::new())
        })
        .clone()
}

fn network(e: reqwest::Error) -> PcoError {
    PcoError::Network(e.to_string())
}

/// The longest wait a 429 may ask for before the request is given up.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(60);

fn retry_after(response: &reqwest::Response) -> Option<Duration> {
    let value = response.headers().get(reqwest::header::RETRY_AFTER)?.to_str().ok()?;
    value.trim().parse::<u64>().ok().map(Duration::from_secs)
}

// ---------------------------------------------------------------------------
// Tokens

/// What a sign-in or a refresh gives. Its Debug hides the tokens.
#[derive(Clone, PartialEq)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: Option<i64>,
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens")
            .field("access_token", &crate::logging::Hidden)
            .field("refresh_token", &crate::logging::hidden(&self.refresh_token))
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<i64>,
}

impl std::fmt::Debug for TokenResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenResponse")
            .field("access_token", &crate::logging::Hidden)
            .field("refresh_token", &crate::logging::hidden(&self.refresh_token))
            .field("expires_in", &self.expires_in)
            .finish()
    }
}

/// POST a form to the token endpoint. `invalid_grant` (a code or refresh
/// token Planning Center won't take) is `Expired`.
async fn token_request(endpoints: &Endpoints, form: &[(&str, &str)]) -> Result<Tokens, PcoError> {
    let response = client().post(endpoints.url("/oauth/token")).form(form).send().await.map_err(network)?;
    let status = response.status().as_u16();
    if !response.status().is_success() {
        let wait = retry_after(&response);
        let body = response.text().await.unwrap_or_default();
        let reason = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v["error"].as_str().map(String::from));
        if reason.as_deref() == Some("invalid_grant") {
            return Err(PcoError::Expired);
        }
        return Err(PcoError::Http { status, retry_after: wait });
    }
    let reply: TokenResponse = response.json().await.map_err(|e| PcoError::BadReply(format!("token response: {}", e)))?;
    crate::logging::register_secret(&reply.access_token);
    if let Some(refresh) = &reply.refresh_token {
        crate::logging::register_secret(refresh);
    }
    Ok(Tokens {
        access_token: reply.access_token,
        refresh_token: reply.refresh_token,
        expires_at: reply.expires_in.map(|s| Utc::now().timestamp() + s),
    })
}

async fn exchange_code(endpoints: &Endpoints, code: &str, verifier: &str, redirect_uri: &str) -> Result<Tokens, PcoError> {
    token_request(
        endpoints,
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("client_id", CLIENT_ID),
            ("redirect_uri", redirect_uri),
            ("code_verifier", verifier),
        ],
    )
    .await
}

/// New tokens for `refresh_token`. Planning Center rotates it: the answer
/// has the one to keep (if it has none, the old one stays good).
pub async fn refresh_tokens(endpoints: &Endpoints, refresh_token: &str) -> Result<Tokens, PcoError> {
    let mut tokens = token_request(
        endpoints,
        &[("grant_type", "refresh_token"), ("refresh_token", refresh_token), ("client_id", CLIENT_ID)],
    )
    .await?;
    if tokens.refresh_token.is_none() {
        tokens.refresh_token = Some(refresh_token.to_string());
    }
    Ok(tokens)
}

/// Tell Planning Center a token is no longer used.
pub async fn revoke(endpoints: &Endpoints, token: &str) -> Result<(), PcoError> {
    let response = client()
        .post(endpoints.url("/oauth/revoke"))
        .timeout(Duration::from_secs(10))
        .form(&[("token", token), ("client_id", CLIENT_ID)])
        .send()
        .await
        .map_err(network)?;
    if !response.status().is_success() {
        return Err(PcoError::Http { status: response.status().as_u16(), retry_after: None });
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Sign-in

/// Only one Planning Center sign-in listens at a time (see
/// `youtube::SignInSlot`); its own type, so Tauri manages it apart from
/// YouTube's.
#[derive(Default)]
pub struct SignInSlot(pub crate::youtube::SignInSlot);

/// How one sign-in runs.
pub struct SignInFlow {
    pub endpoints: Endpoints,
    /// Where to listen for the browser: the registered port in the app,
    /// any free one in tests.
    pub bind: String,
    pub timeout: Duration,
    pub open_browser: Box<dyn Fn(&str) -> Result<(), String> + Send + Sync>,
    pub cancel: CancellationToken,
}

impl SignInFlow {
    pub fn new(cancel: CancellationToken) -> Self {
        SignInFlow {
            endpoints: Endpoints::pco(),
            bind: format!("127.0.0.1:{}", REDIRECT_PORT),
            timeout: Duration::from_secs(5 * 60),
            open_browser: Box::new(|url| crate::tools::os_open(crate::tools::OsOpen::Url(url))),
            cancel,
        }
    }
}

pub const PORT_BUSY: &str = "Planning Center sign-in needs port 47819 on this computer, and another program is using it. Quit it (or finish the other sign-in) and try again.";

/// Listen on `addr`. A sign-in just cancelled may still be letting go of
/// the port, so a busy one is tried again for a moment.
async fn listen(addr: &str) -> Result<TcpListener, String> {
    let mut tries = 0;
    loop {
        match TcpListener::bind(addr).await {
            Ok(listener) => return Ok(listener),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && tries < 10 => {
                tries += 1;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => return Err(PORT_BUSY.into()),
            Err(e) => return Err(format!("Couldn't start the sign-in: {}", e)),
        }
    }
}

/// A finished sign-in: the tokens and whose they are.
#[derive(Debug, Clone)]
pub struct SignedIn {
    pub tokens: Tokens,
    pub organization_id: Option<String>,
    pub organization_name: Option<String>,
    pub user_name: Option<String>,
}

impl SignedIn {
    pub fn into_auth(self) -> PlanningCenterAuth {
        PlanningCenterAuth {
            access_token: Some(self.tokens.access_token),
            refresh_token: self.tokens.refresh_token,
            expires_at: self.tokens.expires_at,
            organization_id: self.organization_id,
            organization_name: self.organization_name,
            user_name: self.user_name,
            expired: false,
        }
    }
}

/// Sign in with the system browser, then read whose account it is.
pub async fn sign_in(flow: &SignInFlow) -> Result<SignedIn, String> {
    let listener = listen(&flow.bind).await?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect_uri = format!("http://127.0.0.1:{}{}", port, REDIRECT_PATH);
    let oauth_state = uuid::Uuid::new_v4().to_string();
    let verifier = crate::youtube::pkce_verifier();
    let auth_url = format!(
        "{}?client_id={}&redirect_uri={}&response_type=code&scope={}&state={}&code_challenge={}&code_challenge_method=S256",
        flow.endpoints.url("/oauth/authorize"),
        CLIENT_ID,
        urlencoding::encode(&redirect_uri),
        SCOPE,
        urlencoding::encode(&oauth_state),
        crate::youtube::pkce_challenge(&verifier)
    );
    log::info!("Opening the browser for the Planning Center sign-in; waiting on port {}", port);
    (flow.open_browser)(&auth_url)?;

    let (endpoints, verifier, redirect_uri) = (&flow.endpoints, &verifier, &redirect_uri);
    let page = crate::youtube::done_page("Signed in to Planning Center");
    let tokens = crate::youtube::await_callback(&listener, &oauth_state, flow.timeout, &flow.cancel, &page, move |code| async move {
        exchange_code(endpoints, &code, verifier, redirect_uri).await.map_err(|e| {
            log::warn!("Finishing the Planning Center sign-in failed: {}", e);
            match e {
                PcoError::Expired => "Planning Center didn't accept the sign-in. Try again.".to_string(),
                e => e.user_message(),
            }
        })
    })
    .await?;
    drop(listener);

    // Whose account: shown in Settings, and how a refresh tells the
    // account didn't change. Not worth failing the sign-in over.
    let (organization, me) = tokio::join!(
        get_once(&flow.endpoints, &tokens.access_token, "/services/v2"),
        get_once(&flow.endpoints, &tokens.access_token, "/services/v2/me"),
    );
    let organization = organization.inspect_err(|e| log::warn!("Couldn't read the Planning Center organization: {}", e)).ok();
    let me = me.inspect_err(|e| log::warn!("Couldn't read the Planning Center user: {}", e)).ok();
    let text = |v: &serde_json::Value| v.as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let user_name = me.as_ref().and_then(|m| {
        let a = &m["data"]["attributes"];
        text(&a["full_name"]).or_else(|| {
            let name = format!("{} {}", a["first_name"].as_str().unwrap_or(""), a["last_name"].as_str().unwrap_or(""));
            text(&serde_json::Value::String(name))
        })
    });
    Ok(SignedIn {
        tokens,
        organization_id: organization.as_ref().and_then(|o| text(&o["data"]["id"])),
        organization_name: organization.as_ref().and_then(|o| text(&o["data"]["attributes"]["name"])),
        user_name,
    })
}

// ---------------------------------------------------------------------------
// The access token

/// One refresh at a time, app-wide (like YouTube's `commands::REFRESH`,
/// and with the same rules: taken before AppState's lock, never while
/// holding any other lock).
pub static REFRESH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(PartialEq)]
struct AuthSnapshot {
    access: Option<String>,
    refresh: Option<String>,
    organization_id: Option<String>,
    expiring: bool,
}

async fn snapshot(state: &AppStateHandle) -> Result<AuthSnapshot, PcoError> {
    let g = state.lock().await;
    let auth = g.settings.planning_center_auth.as_ref().ok_or(PcoError::NotSignedIn)?;
    if auth.expired {
        return Err(PcoError::Expired);
    }
    Ok(AuthSnapshot {
        access: auth.access_token.clone(),
        refresh: auth.refresh_token.clone(),
        organization_id: auth.organization_id.clone(),
        expiring: auth.expires_at.map(|exp| exp - Utc::now().timestamp() < 300).unwrap_or(true),
    })
}

/// A valid access token, renewed when it's about to expire or `force` is
/// set (after a 401).
///
/// - Single flight: refreshes take `refresh_lock`; a caller that waited
///   finds the token another one fetched meanwhile and uses it.
/// - Compare and swap: the result is written back only if the account
///   (organization and refresh token) is still the one it was fetched for.
/// - The rotated refresh token is always the one saved.
/// - A refused refresh marks the sign-in expired (`PlanningCenterAuth::expired`).
pub async fn access_token(state: &AppStateHandle, endpoints: &Endpoints, force: bool, refresh_lock: &tokio::sync::Mutex<()>) -> Result<String, PcoError> {
    let seen = snapshot(state).await?;
    if !force && !seen.expiring {
        if let Some(access) = seen.access {
            return Ok(access);
        }
    }

    let _one = refresh_lock.lock().await;
    let current = snapshot(state).await?;
    if current.access.is_some() && current.access != seen.access && !current.expiring {
        return Ok(current.access.unwrap_or_default());
    }
    let refresh = current.refresh.clone().ok_or(PcoError::NotSignedIn)?;
    let result = refresh_tokens(endpoints, &refresh).await;

    let mut g = state.lock().await;
    let Some(auth) = g.settings.planning_center_auth.as_mut() else {
        return Err(PcoError::NotSignedIn);
    };
    if auth.organization_id != current.organization_id || auth.refresh_token.as_ref() != Some(&refresh) {
        log::warn!("The Planning Center account changed during a token refresh; not saving it");
        return Err(PcoError::AccountChanged);
    }
    let tokens = match result {
        Ok(tokens) => tokens,
        Err(PcoError::Expired) => {
            log::warn!("The Planning Center sign-in has expired (the refresh token was refused)");
            auth.expired = true;
            auth.access_token = None;
            if let Err(e) = g.save() {
                log::error!("Failed to save the expired sign-in: {}", e);
            }
            return Err(PcoError::Expired);
        }
        Err(e) => {
            log::warn!("Renewing the Planning Center sign-in failed: {}", e);
            return Err(e);
        }
    };
    auth.access_token = Some(tokens.access_token.clone());
    auth.refresh_token = tokens.refresh_token.clone();
    auth.expires_at = tokens.expires_at;
    if let Err(e) = g.save() {
        log::error!("Failed to save the renewed Planning Center sign-in: {}", e);
    }
    drop(g);
    log::info!("Renewed the Planning Center sign-in");
    Ok(tokens.access_token)
}

/// On start: renew the sign-in, so it stays signed in (a refresh token
/// lasts 90 days from the last renewal) and an expired one shows as such.
pub async fn refresh_on_start(state: &AppStateHandle, endpoints: &Endpoints) {
    let signed_in = state.lock().await.settings.planning_center_auth.as_ref().is_some_and(|a| a.signed_in());
    if signed_in {
        // Its own log lines say how it went.
        let _ = access_token(state, endpoints, true, &REFRESH).await;
    }
}

// ---------------------------------------------------------------------------
// The API

/// One GET with `token`, a 429 waited out (as long as Planning Center asks,
/// up to MAX_RETRY_AFTER, three times).
async fn get_once(endpoints: &Endpoints, token: &str, path: &str) -> Result<serde_json::Value, PcoError> {
    let mut waits = 0;
    loop {
        let response = client().get(endpoints.url(path)).bearer_auth(token).send().await.map_err(network)?;
        let status = response.status().as_u16();
        if status == 429 && waits < 3 {
            let wait = retry_after(&response).unwrap_or(Duration::from_secs(2));
            if wait <= MAX_RETRY_AFTER {
                waits += 1;
                log::info!("Planning Center asked to wait {}s", wait.as_secs());
                tokio::time::sleep(wait).await;
                continue;
            }
        }
        if !response.status().is_success() {
            return Err(PcoError::Http { status, retry_after: retry_after(&response) });
        }
        return response.json().await.map_err(|e| PcoError::BadReply(e.to_string()));
    }
}

/// Requests as the signed-in account.
pub struct Api<'a> {
    pub endpoints: &'a Endpoints,
    pub state: &'a AppStateHandle,
    pub refresh_lock: &'a tokio::sync::Mutex<()>,
}

impl<'a> Api<'a> {
    pub fn new(endpoints: &'a Endpoints, state: &'a AppStateHandle) -> Self {
        Api { endpoints, state, refresh_lock: &REFRESH }
    }

    /// GET `path`; a 401 renews the token once and asks again.
    async fn get(&self, path: &str) -> Result<serde_json::Value, PcoError> {
        let token = access_token(self.state, self.endpoints, false, self.refresh_lock).await?;
        match get_once(self.endpoints, &token, path).await {
            Err(PcoError::Http { status: 401, .. }) => {
                let token = access_token(self.state, self.endpoints, true, self.refresh_lock).await?;
                get_once(self.endpoints, &token, path).await
            }
            other => other,
        }
    }

    pub async fn service_types(&self) -> Result<Vec<ServiceType>, PcoError> {
        let reply = self.get("/services/v2/service_types?per_page=100").await?;
        let mut types: Vec<(i64, ServiceType)> = resources(&reply["data"])
            .filter_map(|r| {
                let id = r["id"].as_str()?.to_string();
                let name = r["attributes"]["name"].as_str().unwrap_or("").trim().to_string();
                let sequence = r["attributes"]["sequence"].as_i64().unwrap_or(i64::MAX);
                Some((sequence, ServiceType { name: if name.is_empty() { format!("Service type {}", id) } else { name }, id }))
            })
            .collect();
        // In the church's own order.
        types.sort_by_key(|(sequence, _)| *sequence);
        Ok(types.into_iter().map(|(_, t)| t).collect())
    }

    /// The service times of `service_type`'s plans around `at`'s day.
    async fn service_times(&self, service_type: &ServiceType, at: DateTime<FixedOffset>) -> Result<Vec<ServiceTime>, PcoError> {
        // The filter compares against the plans' local dates; a day either
        // side covers any time zone.
        let day = at.date_naive();
        let path = format!(
            "/services/v2/service_types/{}/plans?filter=after,before&after={}&before={}&include=plan_times&per_page=25",
            urlencoding::encode(&service_type.id),
            day - ChronoDuration::days(1),
            day + ChronoDuration::days(2),
        );
        Ok(service_times_in(&self.get(&path).await?, service_type))
    }

    /// Who preaches at `service_type_id`, for the speakers list (see
    /// `rank_speakers`): the roster of its main-sermon positions and who
    /// was scheduled in them in its last SPEAKER_HISTORY_PLANS plans.
    pub async fn speakers_list(&self, service_type_id: &str) -> Result<Vec<String>, PcoError> {
        let base = format!("/services/v2/service_types/{}", urlencoding::encode(service_type_id));
        let positions = self.get(&format!("{}/team_positions?per_page=100", base)).await?;
        let mut roster = Vec::new();
        for position in resources(&positions["data"]) {
            let (Some(id), Some(name)) = (position["id"].as_str(), position["attributes"]["name"].as_str()) else { continue };
            if main_sermon_rank(name).is_none() {
                continue;
            }
            let reply = self
                .get(&format!("{}/team_positions/{}/person_team_position_assignments?per_page=100&include=person", base, urlencoding::encode(id)))
                .await?;
            roster.extend(resources(&reply["included"]).filter(|r| r["type"] == "Person").filter_map(person_name));
        }
        let plans = self.get(&format!("{}/plans?filter=past&order=-sort_date&per_page={}", base, SPEAKER_HISTORY_PLANS)).await?;
        let mut scheduled = Vec::new();
        for plan in resources(&plans["data"]) {
            let Some(id) = plan["id"].as_str() else { continue };
            let people = self.get(&format!("{}/plans/{}/team_members?per_page=100", base, urlencoding::encode(id))).await?;
            scheduled.extend(speakers(&people).into_iter().filter(|(position, _)| main_sermon_rank(position).is_some()).map(|(_, name)| name));
        }
        let list = rank_speakers(&roster, &scheduled);
        log::info!("Planning Center speakers: {} on the roster, {} scheduled, {} names", roster.len(), scheduled.len(), list.len());
        Ok(list)
    }

    /// The plan whose service `at` falls in (see `pick_service`), with its
    /// context for the AI. None when no plan's service window holds it.
    pub async fn find_plan(&self, service_type_id: &str, at: DateTime<FixedOffset>) -> Result<Option<PlanMatch>, PcoError> {
        let types: Vec<ServiceType> = self.service_types().await?.into_iter().filter(|t| t.id == service_type_id).collect();
        if types.is_empty() {
            log::warn!("The chosen Planning Center service type {} isn't there any more", service_type_id);
            return Ok(None);
        }
        let mut times = Vec::new();
        for service_type in &types {
            times.extend(self.service_times(service_type, at).await?);
        }
        let Some(time) = pick_service(&times, at.with_timezone(&Utc)) else {
            log::info!(
                "No Planning Center service around {} ({} service times in {} service types)",
                at.to_rfc3339(),
                times.len(),
                types.len()
            );
            return Ok(None);
        };
        let base = format!(
            "/services/v2/service_types/{}/plans/{}",
            urlencoding::encode(&time.service_type_id),
            urlencoding::encode(&time.plan_id)
        );
        let items = self.get(&format!("{}/items?per_page=100", base)).await?;
        let people = self.get(&format!("{}/team_members?per_page=100", base)).await?;
        let speakers = speakers(&people);
        let main_speaker = main_speaker(&speakers);
        let items = plan_items(&items);
        let has_sermon = has_sermon(main_speaker.as_deref(), &items);
        let context = plan_context(time, &items, &speakers, at.offset());
        log::info!(
            "Matched Planning Center plan {} ({}) starting {}",
            time.plan_id,
            time.service_type_name,
            time.starts_at.to_rfc3339()
        );
        log::info!(
            "The plan's team {} the main sermon's speaker; the plan {}",
            if main_speaker.is_some() { "names" } else { "doesn't name" },
            if has_sermon { "has a sermon" } else { "has no sermon" }
        );
        Ok(Some(PlanMatch {
            plan_id: time.plan_id.clone(),
            service_type_id: time.service_type_id.clone(),
            service_type: time.service_type_name.clone(),
            plan_title: time.plan_title.clone(),
            starts_at: time.starts_at.to_rfc3339(),
            plan_url: plan_url(&time.plan_id),
            context,
            main_speaker,
            has_sermon,
        }))
    }
}

/// JSON:API's `data`, one resource or a list, as a list.
fn resources(data: &serde_json::Value) -> impl Iterator<Item = &serde_json::Value> {
    let list: Vec<&serde_json::Value> = match data {
        serde_json::Value::Array(items) => items.iter().collect(),
        serde_json::Value::Object(_) => vec![data],
        _ => Vec::new(),
    };
    list.into_iter()
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ServiceType {
    pub id: String,
    pub name: String,
}

/// One service of a plan (a plan can have several: 9 and 11 o'clock).
#[derive(Debug, Clone, PartialEq)]
pub struct ServiceTime {
    pub plan_id: String,
    pub service_type_id: String,
    pub service_type_name: String,
    pub plan_title: Option<String>,
    pub series_title: Option<String>,
    pub starts_at: DateTime<Utc>,
    pub ends_at: Option<DateTime<Utc>>,
}

fn instant(v: &serde_json::Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(v.as_str()?).ok().map(|t| t.with_timezone(&Utc))
}

fn text(v: &serde_json::Value) -> Option<String> {
    v.as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// The service times in a plans reply (with `include=plan_times`). Times
/// are linked from the plan's `plan_times` relationship, or back from the
/// time's `plan`. Rehearsals and other times are left out.
pub fn service_times_in(reply: &serde_json::Value, service_type: &ServiceType) -> Vec<ServiceTime> {
    let included: Vec<&serde_json::Value> = resources(&reply["included"]).filter(|r| r["type"] == "PlanTime").collect();
    let mut out = Vec::new();
    for plan in resources(&reply["data"]) {
        let Some(plan_id) = plan["id"].as_str() else { continue };
        let linked: Vec<&str> = resources(&plan["relationships"]["plan_times"]["data"]).filter_map(|r| r["id"].as_str()).collect();
        for time in &included {
            let id = time["id"].as_str().unwrap_or("");
            let back = time["relationships"]["plan"]["data"]["id"].as_str();
            if !(linked.contains(&id) || back == Some(plan_id)) {
                continue;
            }
            let a = &time["attributes"];
            if a["time_type"].as_str() != Some("service") {
                continue;
            }
            let Some(starts_at) = instant(&a["starts_at"]) else { continue };
            out.push(ServiceTime {
                plan_id: plan_id.to_string(),
                service_type_id: service_type.id.clone(),
                service_type_name: service_type.name.clone(),
                plan_title: text(&plan["attributes"]["title"]),
                series_title: text(&plan["attributes"]["series_title"]),
                starts_at,
                ends_at: instant(&a["ends_at"]),
            });
        }
    }
    out
}

/// How long before a service starts, and after it ends, a recording still
/// counts as of that service.
const MATCH_MARGIN_MINUTES: i64 = 60;
/// A service without an end time is taken to last this long.
const DEFAULT_SERVICE_HOURS: i64 = 2;

/// The service a recording started at `at` belongs to: the one whose
/// window (from an hour before it starts to an hour after it ends) holds
/// it; of several, the one starting nearest.
pub fn pick_service(times: &[ServiceTime], at: DateTime<Utc>) -> Option<&ServiceTime> {
    let margin = ChronoDuration::minutes(MATCH_MARGIN_MINUTES);
    times
        .iter()
        .filter(|t| {
            let end = t.ends_at.filter(|e| *e > t.starts_at).unwrap_or(t.starts_at + ChronoDuration::hours(DEFAULT_SERVICE_HOURS));
            at >= t.starts_at - margin && at <= end + margin
        })
        .min_by_key(|t| (at - t.starts_at).num_seconds().abs())
}

/// One item of a plan, songs left out.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanItem {
    pub title: String,
    pub description: Option<String>,
    pub details: Option<String>,
}

/// The longest description or details text kept per item.
const MAX_ITEM_TEXT: usize = 300;

/// The plan's items in order, without songs; details as plain text.
pub fn plan_items(reply: &serde_json::Value) -> Vec<PlanItem> {
    let mut items: Vec<(i64, PlanItem)> = resources(&reply["data"])
        .filter(|r| r["attributes"]["item_type"].as_str() != Some("song"))
        .filter_map(|r| {
            let a = &r["attributes"];
            let cap = |s: String| truncate_chars(&s, MAX_ITEM_TEXT);
            let item = PlanItem {
                title: text(&a["title"])?,
                description: text(&a["description"]).map(cap),
                details: a["html_details"].as_str().map(plain_text).filter(|t| !t.is_empty()).map(cap),
            };
            Some((a["sequence"].as_i64().unwrap_or(i64::MAX), item))
        })
        .collect();
    items.sort_by_key(|(sequence, _)| *sequence);
    items.into_iter().map(|(_, item)| item).collect()
}

/// Positions whose names say they speak: "Main Sermon", "Preacher",
/// "Speaker", "Word", "Message", "Проповедь", "Слово".
fn is_speaking_role(position: &str) -> bool {
    let p = position.to_lowercase();
    ["sermon", "preach", "speak", "word", "message", "проповед", "слово"].iter().any(|w| p.contains(w))
}

/// (position, name) of the plan's speaking roles, declined ones left out.
pub fn speakers(reply: &serde_json::Value) -> Vec<(String, String)> {
    resources(&reply["data"])
        .filter_map(|r| {
            let a = &r["attributes"];
            let position = text(&a["team_position_name"])?;
            let name = text(&a["name"])?;
            (is_speaking_role(&position) && a["status"].as_str() != Some("D")).then_some((position, name))
        })
        .collect()
}

/// The person scheduled for the main sermon, from the plan's team: the
/// first speaking role whose position says so, in this order ("Main
/// Sermon", then "Preacher", ...). Short talks ("Short Word") never count.
/// None when nobody is scheduled for one; the AI then reads the items.
pub fn main_speaker(speakers: &[(String, String)]) -> Option<String> {
    speakers
        .iter()
        .enumerate()
        .filter_map(|(i, (position, name))| main_sermon_rank(position).map(|rank| ((rank, i), name)))
        .min_by_key(|(key, _)| *key)
        .map(|(_, name)| name.clone())
}

/// How surely a team position is the main sermon's: 0 for "Main Sermon",
/// then "Preacher", "Проповедь", "Sermon", "Speaker", "Message". None for
/// any other position, and for short talks ("Short Word", "Short Sermon").
pub fn main_sermon_rank(position: &str) -> Option<usize> {
    const MAIN: [&str; 6] = ["main sermon", "preach", "проповед", "sermon", "speaker", "message"];
    let p = position.to_lowercase();
    if p.contains("short") {
        return None;
    }
    MAIN.iter().position(|kind| p.contains(kind))
}

/// How many past plans `Api::speakers_list` reads.
const SPEAKER_HISTORY_PLANS: usize = 30;

/// The speakers list from Planning Center: those scheduled for the main
/// sermon in recent plans, most often first, then the rest of the
/// positions' roster by name. Names are unique ignoring case.
pub fn rank_speakers(roster: &[String], scheduled: &[String]) -> Vec<String> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for name in scheduled {
        match counts.iter_mut().find(|(n, _)| n.to_lowercase() == name.to_lowercase()) {
            Some((_, c)) => *c += 1,
            None => counts.push((name.clone(), 1)),
        }
    }
    // Most often first; the earlier plan (they come newest first) breaks a tie.
    counts.sort_by(|a, b| b.1.cmp(&a.1));
    let mut out: Vec<String> = counts.into_iter().map(|(n, _)| n).collect();
    let mut rest: Vec<&String> = roster.iter().filter(|r| !out.iter().any(|n| n.to_lowercase() == r.to_lowercase())).collect();
    rest.sort_by_key(|r| r.to_lowercase());
    for r in rest {
        if !out.iter().any(|n| n.to_lowercase() == r.to_lowercase()) {
            out.push(r.clone());
        }
    }
    out
}

/// A person's name in an `include=person` reply.
fn person_name(person: &serde_json::Value) -> Option<String> {
    let a = &person["attributes"];
    text(&a["full_name"]).or_else(|| {
        let name = format!("{} {}", a["first_name"].as_str().unwrap_or(""), a["last_name"].as_str().unwrap_or(""));
        text(&serde_json::Value::String(name))
    })
}

/// Whether the plan has a sermon: someone is down for it in the team (see
/// `main_speaker`), or an item is named like one ("Main Sermon",
/// "Sermon & Prayer", "Проповедь 1"). A town hall or a Christmas play has
/// neither, and isn't uploaded by itself.
pub fn has_sermon(main_speaker: Option<&str>, items: &[PlanItem]) -> bool {
    main_speaker.is_some()
        || items.iter().any(|i| {
            let t = i.title.to_lowercase();
            ["sermon", "preach", "проповед", "message"].iter().any(|w| t.contains(w))
        })
}

/// HTML as text: tags gone, the common entities read, spaces collapsed.
pub fn plain_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_chars(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", s[..i].trim_end()),
        None => s.to_string(),
    }
}

/// `s` cut to at most `max` bytes, on a character boundary.
pub fn truncate_bytes(s: &str, max: usize) -> &str {
    let mut end = max.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// What the AI is told about the service: its type and time (in the
/// recording's offset), the plan's titles, who has a speaking role, and
/// the non-song items. At most `modal::MAX_PLAN_CONTEXT` bytes.
pub fn plan_context(time: &ServiceTime, items: &[PlanItem], speakers: &[(String, String)], offset: &FixedOffset) -> String {
    let mut lines = vec![format!(
        "{}, {}",
        time.service_type_name,
        time.starts_at.with_timezone(offset).format("%A %B %-d %Y, %-I:%M %p")
    )];
    if let Some(name) = main_speaker(speakers) {
        lines.push(format!("Main sermon speaker (scheduled in the plan's team): {}", name));
    }
    if let Some(title) = &time.plan_title {
        lines.push(format!("Plan title: {}", title));
    }
    if let Some(series) = &time.series_title {
        lines.push(format!("Series: {}", series));
    }
    if !speakers.is_empty() {
        lines.push("Speaking roles:".into());
        lines.extend(speakers.iter().map(|(position, name)| format!("- {}: {}", position, name)));
    }
    if !items.is_empty() {
        lines.push("Items in order (songs left out):".into());
        for item in items {
            let mut line = format!("- {}", item.title);
            for extra in [&item.description, &item.details].into_iter().flatten() {
                line.push_str(" | ");
                line.push_str(extra);
            }
            lines.push(line);
        }
    }
    truncate_bytes(&lines.join("\n"), crate::modal::MAX_PLAN_CONTEXT).to_string()
}

/// The plan a recording was matched to, kept in its folder (plan.json) so
/// a reprocess uses it again and the review can show it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanMatch {
    pub plan_id: String,
    pub service_type_id: String,
    pub service_type: String,
    #[serde(default)]
    pub plan_title: Option<String>,
    /// When the matched service starts (RFC 3339, UTC).
    pub starts_at: String,
    pub plan_url: String,
    /// What the AI was told (see `plan_context`). Names, not secrets, but
    /// never logged.
    pub context: String,
    /// Who is scheduled for the main sermon in the plan's team (see
    /// `main_speaker`): the speaker, ahead of the AI's guess.
    #[serde(default)]
    pub main_speaker: Option<String>,
    /// Whether the plan has a sermon at all (see `has_sermon`).
    #[serde(default)]
    pub has_sermon: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// One request the mock saw.
    #[derive(Debug, Clone)]
    struct Seen {
        method: String,
        path: String,
        user_agent: String,
        authorization: String,
        body: String,
    }

    /// A local Planning Center: answers each request with the first of
    /// `replies` queued for its path (by prefix), else `routes`, else 404.
    #[derive(Clone, Default)]
    struct Mock {
        base: String,
        seen: Arc<Mutex<Vec<Seen>>>,
        routes: Arc<Mutex<Vec<(String, u16, String, String)>>>,
        queued: Arc<Mutex<VecDeque<(String, u16, String, String)>>>,
        /// How long each answer takes.
        delay: Arc<Mutex<Duration>>,
    }

    impl Mock {
        async fn start() -> Mock {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let mock = Mock { base: format!("http://{}", listener.local_addr().unwrap()), ..Default::default() };
            let m = mock.clone();
            tokio::spawn(async move {
                loop {
                    let Ok((mut sock, _)) = listener.accept().await else { return };
                    let m = m.clone();
                    tokio::spawn(async move {
                        let mut buf = Vec::new();
                        let mut chunk = [0u8; 8192];
                        let head_end = loop {
                            let Ok(n) = sock.read(&mut chunk).await else { return };
                            if n == 0 {
                                return;
                            }
                            buf.extend_from_slice(&chunk[..n]);
                            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                break i + 4;
                            }
                        };
                        let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                        let header = |name: &str| {
                            head.lines()
                                .find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string()))
                                .unwrap_or_default()
                        };
                        let length: usize = header("content-length").parse().unwrap_or(0);
                        while buf.len() < head_end + length {
                            let Ok(n) = sock.read(&mut chunk).await else { return };
                            if n == 0 {
                                break;
                            }
                            buf.extend_from_slice(&chunk[..n]);
                        }
                        let mut first = head.lines().next().unwrap_or("").split(' ');
                        let seen = Seen {
                            method: first.next().unwrap_or("").into(),
                            path: first.next().unwrap_or("").into(),
                            user_agent: header("user-agent"),
                            authorization: header("authorization"),
                            body: String::from_utf8_lossy(&buf[head_end..]).to_string(),
                        };
                        let (status, headers, body) = m.answer(&seen.path);
                        m.seen.lock().unwrap().push(seen);
                        let delay = *m.delay.lock().unwrap();
                        tokio::time::sleep(delay).await;
                        let reply = format!(
                            "HTTP/1.1 {} X\r\nContent-Type: application/json\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n{}",
                            status,
                            headers,
                            body.len(),
                            body
                        );
                        let _ = sock.write_all(reply.as_bytes()).await;
                    });
                }
            });
            mock
        }

        fn answer(&self, path: &str) -> (u16, String, String) {
            let mut queued = self.queued.lock().unwrap();
            if let Some(i) = queued.iter().position(|(p, ..)| path.starts_with(p.as_str())) {
                let (_, status, headers, body) = queued.remove(i).unwrap();
                return (status, headers, body);
            }
            let routes = self.routes.lock().unwrap();
            // The longest matching prefix.
            routes
                .iter()
                .filter(|(p, ..)| path.starts_with(p.as_str()))
                .max_by_key(|(p, ..)| p.len())
                .map(|(_, status, headers, body)| (*status, headers.clone(), body.clone()))
                .unwrap_or((404, String::new(), "{}".into()))
        }

        fn route(&self, path: &str, status: u16, body: &str) {
            self.routes.lock().unwrap().push((path.into(), status, String::new(), body.into()));
        }

        fn once(&self, path: &str, status: u16, headers: &str, body: &str) {
            self.queued.lock().unwrap().push_back((path.into(), status, headers.into(), body.into()));
        }

        fn seen(&self) -> Vec<Seen> {
            self.seen.lock().unwrap().clone()
        }

        fn endpoints(&self) -> Endpoints {
            Endpoints { base: self.base.clone() }
        }
    }

    const TOKENS: &str = r#"{"access_token":"pco-access-new-0001","token_type":"bearer","expires_in":7200,"refresh_token":"pco-refresh-new-0002","scope":"services","created_at":1798000000}"#;

    fn signed_in(access: Option<&str>, expires_at: i64) -> AppStateHandle {
        let mut s = AppState::for_test();
        s.settings.planning_center_auth = Some(PlanningCenterAuth {
            access_token: access.map(String::from),
            refresh_token: Some("pco-refresh-old-0003".into()),
            expires_at: Some(expires_at),
            organization_id: Some("101".into()),
            organization_name: Some("Test Church".into()),
            user_name: Some("Test Admin".into()),
            expired: false,
        });
        Arc::new(tokio::sync::Mutex::new(s))
    }

    fn form(body: &str) -> std::collections::HashMap<String, String> {
        body.split('&')
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (k.to_string(), urlencoding::decode(&v.replace('+', " ")).unwrap().to_string()))
            .collect()
    }

    // --- Sign-in ----------------------------------------------------------

    struct Running {
        handle: tokio::task::JoinHandle<Result<SignedIn, String>>,
        url: String,
    }

    async fn start(mock: &Mock, cancel: CancellationToken) -> Running {
        let (seen, mut opened) = tokio::sync::mpsc::unbounded_channel::<String>();
        let flow = SignInFlow {
            endpoints: mock.endpoints(),
            bind: "127.0.0.1:0".into(),
            timeout: Duration::from_secs(10),
            open_browser: Box::new(move |url| {
                let _ = seen.send(url.to_string());
                Ok(())
            }),
            cancel,
        };
        let handle = tokio::spawn(async move { sign_in(&flow).await });
        let url = tokio::time::timeout(Duration::from_secs(10), opened.recv()).await.unwrap().unwrap();
        Running { handle, url }
    }

    fn param(url: &str, name: &str) -> String {
        let (_, query) = url.split_once('?').unwrap();
        form(query).remove(name).unwrap_or_default()
    }

    #[tokio::test]
    async fn signs_in_with_pkce_and_reads_the_account() {
        use base64::Engine;
        use sha2::Digest;
        let mock = Mock::start().await;
        mock.route("/oauth/token", 200, TOKENS);
        mock.route("/services/v2/me", 200, r#"{"data":{"type":"Person","id":"7","attributes":{"full_name":"Test Admin"}}}"#);
        mock.route("/services/v2", 200, r#"{"data":{"type":"Organization","id":"101","attributes":{"name":"Test Church"}}}"#);
        let run = start(&mock, CancellationToken::new()).await;

        assert!(run.url.starts_with(&format!("{}/oauth/authorize?", mock.base)), "{}", run.url);
        assert_eq!(param(&run.url, "client_id"), CLIENT_ID);
        assert_eq!(param(&run.url, "scope"), "services");
        assert_eq!(param(&run.url, "response_type"), "code");
        assert_eq!(param(&run.url, "code_challenge_method"), "S256");
        let redirect = param(&run.url, "redirect_uri");
        assert!(redirect.starts_with("http://127.0.0.1:") && redirect.ends_with("/callback"), "{redirect}");

        // The browser comes back (a wrong state first, which is ignored).
        let back = |state: &str| format!("{}?code=pco-code-0004&state={}", redirect, state);
        assert_eq!(reqwest::get(back("wrong")).await.unwrap().status(), 404);
        let page = reqwest::get(back(&param(&run.url, "state"))).await.unwrap().text().await.unwrap();
        assert!(page.contains("Signed in to Planning Center"), "{page}");

        let done = run.handle.await.unwrap().unwrap();
        assert_eq!(done.tokens.access_token, "pco-access-new-0001");
        assert_eq!(done.tokens.refresh_token.as_deref(), Some("pco-refresh-new-0002"));
        assert!(done.tokens.expires_at.unwrap() > Utc::now().timestamp() + 7000);
        assert_eq!(done.organization_id.as_deref(), Some("101"));
        assert_eq!(done.organization_name.as_deref(), Some("Test Church"));
        assert_eq!(done.user_name.as_deref(), Some("Test Admin"));

        let seen = mock.seen();
        let exchange = seen.iter().find(|s| s.path == "/oauth/token").unwrap();
        assert_eq!(exchange.method, "POST");
        let sent = form(&exchange.body);
        assert_eq!(sent["grant_type"], "authorization_code");
        assert_eq!(sent["code"], "pco-code-0004");
        assert_eq!(sent["client_id"], CLIENT_ID);
        assert_eq!(sent["redirect_uri"], redirect);
        assert!(!sent.contains_key("client_secret"));
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(sent["code_verifier"].as_bytes()));
        assert_eq!(challenge, param(&run.url, "code_challenge"));
        // Every request names the app.
        assert!(seen.iter().all(|s| s.user_agent.starts_with("Sermon Cut/")), "{seen:?}");
        assert!(seen.iter().filter(|s| s.path.starts_with("/services")).all(|s| s.authorization == "Bearer pco-access-new-0001"));
    }

    #[tokio::test]
    async fn the_account_names_are_not_worth_failing_the_sign_in_over() {
        let mock = Mock::start().await;
        mock.route("/oauth/token", 200, TOKENS);
        let run = start(&mock, CancellationToken::new()).await;
        let redirect = param(&run.url, "redirect_uri");
        reqwest::get(format!("{}?code=c&state={}", redirect, param(&run.url, "state"))).await.unwrap();
        let done = run.handle.await.unwrap().unwrap();
        assert_eq!((done.organization_name, done.user_name), (None, None));
    }

    #[tokio::test]
    async fn a_refused_code_says_so_in_the_browser() {
        let mock = Mock::start().await;
        mock.route("/oauth/token", 400, r#"{"error":"invalid_grant","error_description":"pco-secret-detail"}"#);
        let run = start(&mock, CancellationToken::new()).await;
        let redirect = param(&run.url, "redirect_uri");
        let page = reqwest::get(format!("{}?code=c&state={}", redirect, param(&run.url, "state"))).await.unwrap().text().await.unwrap();
        assert!(page.contains("Sign-in failed") && !page.contains("pco-secret-detail"), "{page}");
        let err = run.handle.await.unwrap().unwrap_err();
        assert!(err.contains("didn't accept"), "{err}");
    }

    #[tokio::test]
    async fn a_busy_port_is_explained() {
        let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = taken.local_addr().unwrap().to_string();
        assert_eq!(listen(&addr).await.unwrap_err(), PORT_BUSY);
        // Let go meanwhile: taken.
        let addr2 = addr.clone();
        let late = tokio::spawn(async move { listen(&addr2).await });
        tokio::time::sleep(Duration::from_millis(250)).await;
        drop(taken);
        assert!(late.await.unwrap().is_ok());
    }

    #[tokio::test]
    async fn a_newer_sign_in_cancels_the_waiting_one() {
        let mock = Mock::start().await;
        let slot = SignInSlot::default();
        let (_, first) = slot.0.begin();
        let run = start(&mock, first).await;
        let (_, second) = slot.0.begin();
        assert_eq!(run.handle.await.unwrap().unwrap_err(), crate::youtube::SIGN_IN_REPLACED);
        assert!(!second.is_cancelled());
    }

    // --- Tokens -----------------------------------------------------------

    #[tokio::test]
    async fn a_refresh_saves_the_rotated_refresh_token_once_for_all_callers() {
        let mock = Mock::start().await;
        mock.route("/oauth/token", 200, TOKENS);
        let state = signed_in(Some("pco-access-old-0005"), 0);
        let lock = tokio::sync::Mutex::new(());
        let e = mock.endpoints();
        let (a, b) = tokio::join!(access_token(&state, &e, false, &lock), access_token(&state, &e, false, &lock));
        assert_eq!((a.unwrap(), b.unwrap()), ("pco-access-new-0001".to_string(), "pco-access-new-0001".to_string()));
        let refreshes: Vec<Seen> = mock.seen().into_iter().filter(|s| s.path == "/oauth/token").collect();
        assert_eq!(refreshes.len(), 1);
        let sent = form(&refreshes[0].body);
        assert_eq!((sent["grant_type"].as_str(), sent["refresh_token"].as_str()), ("refresh_token", "pco-refresh-old-0003"));
        assert_eq!(sent["client_id"], CLIENT_ID);
        let auth = state.lock().await.settings.planning_center_auth.clone().unwrap();
        assert_eq!(auth.refresh_token.as_deref(), Some("pco-refresh-new-0002"));
        assert_eq!(auth.access_token.as_deref(), Some("pco-access-new-0001"));
        // Saved, without the access token.
        let file = std::fs::read_to_string(state.lock().await.file.clone().unwrap()).unwrap();
        assert!(file.contains("pco-refresh-new-0002") && !file.contains("pco-access-new-0001"));

        // Fresh now: no request.
        assert_eq!(access_token(&state, &e, false, &lock).await.unwrap(), "pco-access-new-0001");
        assert_eq!(mock.seen().len(), 1);
    }

    #[tokio::test]
    async fn a_refused_refresh_token_marks_the_sign_in_expired() {
        let mock = Mock::start().await;
        mock.route("/oauth/token", 400, r#"{"error":"invalid_grant","error_description":"The provided authorization grant is invalid"}"#);
        let state = signed_in(None, 0);
        let lock = tokio::sync::Mutex::new(());
        assert_eq!(access_token(&state, &mock.endpoints(), false, &lock).await, Err(PcoError::Expired));
        let s = state.lock().await;
        let auth = s.settings.planning_center_auth.as_ref().unwrap();
        assert!(auth.expired && !auth.signed_in());
        assert_eq!(s.settings.view().planning_center_status, "expired");
        assert_eq!(s.settings.view().planning_center_organization.as_deref(), Some("Test Church"));
        drop(s);
        // Not asked again until a new sign-in.
        assert_eq!(access_token(&state, &mock.endpoints(), true, &lock).await, Err(PcoError::Expired));
        assert_eq!(mock.seen().len(), 1);
        assert_eq!(PcoError::Expired.user_message(), SIGN_IN_EXPIRED);
    }

    #[tokio::test]
    async fn a_refresh_for_an_account_switched_away_from_isnt_saved() {
        let mock = Mock::start().await;
        mock.route("/oauth/token", 200, TOKENS);
        *mock.delay.lock().unwrap() = Duration::from_millis(300);
        let state = signed_in(None, 0);
        let lock = tokio::sync::Mutex::new(());
        let e = mock.endpoints();
        let refresh = access_token(&state, &e, false, &lock);
        let switch = async {
            // While the refresh is at the token endpoint.
            while mock.seen().is_empty() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let mut g = state.lock().await;
            let auth = g.settings.planning_center_auth.as_mut().unwrap();
            auth.organization_id = Some("202".into());
            auth.refresh_token = Some("pco-refresh-other-0006".into());
        };
        let (result, _) = tokio::join!(refresh, switch);
        assert_eq!(result, Err(PcoError::AccountChanged));
        let auth = state.lock().await.settings.planning_center_auth.clone().unwrap();
        assert_eq!(auth.refresh_token.as_deref(), Some("pco-refresh-other-0006"));
        assert_eq!(auth.access_token, None);
    }

    #[tokio::test]
    async fn revoking_sends_the_token_and_the_client() {
        let mock = Mock::start().await;
        mock.route("/oauth/revoke", 200, "{}");
        revoke(&mock.endpoints(), "pco-refresh-old-0003").await.unwrap();
        let sent = form(&mock.seen()[0].body);
        assert_eq!((sent["token"].as_str(), sent["client_id"].as_str()), ("pco-refresh-old-0003", CLIENT_ID));
        mock.route("/oauth/revoke", 500, "{}");
        assert!(revoke(&mock.endpoints(), "x").await.is_err());
    }

    /// A sign-in, a renewal, an expired renewal and a matched plan, on the
    /// mock: no token, code, verifier or plan text reaches a log line.
    #[tokio::test]
    async fn nothing_secret_or_from_the_plan_reaches_the_log() {
        crate::logging::capture::install();
        let mock = Mock::start().await;
        mock.route("/oauth/token", 200, TOKENS);
        mock.route("/services/v2/service_types", 200, r#"{"data":[{"type":"ServiceType","id":"11","attributes":{"name":"Youth Service"}}]}"#);
        mock.route("/services/v2/service_types/11/plans?", 200, PLANS);
        mock.route("/services/v2/service_types/11/plans/9001/items", 200, ITEMS);
        mock.route("/services/v2/service_types/11/plans/9001/team_members", 200, PEOPLE);
        let run = start(&mock, CancellationToken::new()).await;
        let redirect = param(&run.url, "redirect_uri");
        reqwest::get(format!("{}?code=pco-code-logged-0009&state={}", redirect, param(&run.url, "state"))).await.unwrap();
        let verifier = || form(&mock.seen()[0].body)["code_verifier"].clone();
        run.handle.await.unwrap().unwrap();
        let verifier = verifier();

        let state = signed_in(Some("pco-access-old-0005"), 0);
        let e = mock.endpoints();
        let lock = tokio::sync::Mutex::new(());
        let api = Api { endpoints: &e, state: &state, refresh_lock: &lock };
        let at = DateTime::parse_from_rfc3339("2026-12-22T19:28:00-08:00").unwrap();
        assert!(api.find_plan("11", at).await.unwrap().is_some());
        mock.route("/oauth/token", 400, r#"{"error":"invalid_grant","error_description":"pco-refresh-new-0002 pco-access-new-0001"}"#);
        assert_eq!(access_token(&state, &e, true, &lock).await, Err(PcoError::Expired));

        let lines = crate::logging::capture::lines();
        let ours = |text: &str| lines.iter().any(|(line, _)| line.contains(text));
        assert!(ours("Matched Planning Center plan 9001 (Youth Service)"), "the match was logged");
        assert!(ours("Renewed the Planning Center sign-in") && ours("sign-in has expired"));
        for (line, raw) in &lines {
            for secret in [
                "pco-access-new-0001",
                "pco-refresh-new-0002",
                "pco-refresh-old-0003",
                "pco-access-old-0005",
                "pco-code-logged-0009",
                verifier.as_str(),
                "Peter Sample",
                "The Light That Came",
            ] {
                assert!(!line.contains(secret), "{} in the log: {}", secret, line);
                assert!(!raw.contains(secret), "{} logged at the call site: {}", secret, raw);
            }
        }
    }

    #[test]
    fn debug_output_hides_the_tokens() {
        let tokens = Tokens { access_token: "pco-access-hidden".into(), refresh_token: Some("pco-refresh-hidden".into()), expires_at: Some(1) };
        let reply: TokenResponse = serde_json::from_str(TOKENS).unwrap();
        let auth = SignedIn { tokens: tokens.clone(), organization_id: None, organization_name: Some("Church".into()), user_name: None }.into_auth();
        for shown in [format!("{:?}", tokens), format!("{:?}", reply), format!("{:?}", auth)] {
            for secret in ["pco-access-hidden", "pco-refresh-hidden", "pco-access-new-0001", "pco-refresh-new-0002"] {
                assert!(!shown.contains(secret), "{shown}");
            }
        }
        assert!(format!("{:?}", auth).contains("Church"));
    }

    // --- The API ----------------------------------------------------------

    #[tokio::test]
    async fn a_401_renews_the_token_once_and_a_429_is_waited_out() {
        let mock = Mock::start().await;
        mock.route("/oauth/token", 200, TOKENS);
        mock.route("/services/v2/service_types", 200, r#"{"data":[{"type":"ServiceType","id":"11","attributes":{"name":"Youth Service"}}]}"#);
        mock.once("/services/v2/service_types", 401, "", r#"{"errors":[]}"#);
        mock.once("/services/v2/service_types", 429, "Retry-After: 1\r\n", r#"{"errors":[]}"#);
        let state = signed_in(Some("pco-access-old-0005"), Utc::now().timestamp() + 3600);
        let e = mock.endpoints();
        let lock = tokio::sync::Mutex::new(());
        let api = Api { endpoints: &e, state: &state, refresh_lock: &lock };
        let started = std::time::Instant::now();
        let types = api.service_types().await.unwrap();
        assert_eq!(types, vec![ServiceType { id: "11".into(), name: "Youth Service".into() }]);
        assert!(started.elapsed() >= Duration::from_secs(1));
        let seen: Vec<(String, String)> = mock.seen().into_iter().map(|s| (s.path, s.authorization)).collect();
        assert_eq!(seen.len(), 4, "{seen:?}");
        assert_eq!(seen[0].1, "Bearer pco-access-old-0005");
        assert_eq!(seen[1].0, "/oauth/token");
        assert!(seen[2..].iter().all(|(_, auth)| auth == "Bearer pco-access-new-0001"));
    }

    #[tokio::test]
    async fn a_429_asking_for_too_long_is_given_up() {
        let mock = Mock::start().await;
        mock.route("/services/v2/service_types", 429, "{}");
        mock.once("/services/v2/service_types", 429, "Retry-After: 3600\r\n", "{}");
        let err = get_once(&mock.endpoints(), "t", "/services/v2/service_types").await.unwrap_err();
        assert_eq!(err, PcoError::Http { status: 429, retry_after: Some(Duration::from_secs(3600)) });
        assert!(err.user_message().contains("busy"));
    }

    // --- Matching ---------------------------------------------------------

    fn utc(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn youth() -> ServiceType {
        ServiceType { id: "11".into(), name: "Youth Service".into() }
    }

    /// Plans as Planning Center sends them (anonymised): `sort_date` is
    /// local time labelled Z and must be ignored; the plan times are UTC.
    const PLANS: &str = r#"{
      "data": [
        {"type":"Plan","id":"9001","attributes":{"title":"Christmas Youth","series_title":null,"sort_date":"2026-12-22T19:30:00Z"},
         "relationships":{"plan_times":{"data":[{"type":"PlanTime","id":"5001"},{"type":"PlanTime","id":"5002"}]}}},
        {"type":"Plan","id":"9002","attributes":{"title":null,"sort_date":"2026-12-23T19:30:00Z"},
         "relationships":{"plan_times":{"data":[]}}}
      ],
      "included": [
        {"type":"PlanTime","id":"5001","attributes":{"time_type":"rehearsal","starts_at":"2026-12-23T02:00:00Z","ends_at":"2026-12-23T03:00:00Z"}},
        {"type":"PlanTime","id":"5002","attributes":{"time_type":"service","starts_at":"2026-12-23T03:30:00Z","ends_at":"2026-12-23T05:00:00Z"}},
        {"type":"PlanTime","id":"5003","attributes":{"time_type":"service","starts_at":"2026-12-24T03:30:00Z","ends_at":null},
         "relationships":{"plan":{"data":{"type":"Plan","id":"9002"}}}}
      ]
    }"#;

    #[test]
    fn service_times_come_from_the_plan_times_not_the_sort_date() {
        let times = service_times_in(&serde_json::from_str(PLANS).unwrap(), &youth());
        assert_eq!(times.len(), 2, "the rehearsal is left out");
        assert_eq!(times[0].plan_id, "9001");
        assert_eq!(times[0].starts_at, utc("2026-12-23T03:30:00Z"));
        assert_eq!(times[0].plan_title.as_deref(), Some("Christmas Youth"));
        // Linked back from the time instead.
        assert_eq!((times[1].plan_id.as_str(), times[1].ends_at), ("9002", None));

        // A recording started at 7:25 pm Pacific on the 22nd (03:25 UTC on
        // the 23rd) is the 9001 service, though sort_date's "19:30Z" would
        // put it hours away.
        let at = utc("2026-12-23T03:25:00Z");
        assert_eq!(pick_service(&times, at).unwrap().plan_id, "9001");
    }

    fn time(plan: &str, starts: &str, ends: Option<&str>) -> ServiceTime {
        ServiceTime {
            plan_id: plan.into(),
            service_type_id: "11".into(),
            service_type_name: "Youth Service".into(),
            plan_title: None,
            series_title: None,
            starts_at: utc(starts),
            ends_at: ends.map(utc),
        }
    }

    #[test]
    fn two_services_the_same_day_go_to_the_nearest_start() {
        // 9:00–10:30 and 11:00–12:30 (UTC here); their windows overlap.
        let times = [time("early", "2026-12-20T17:00:00Z", Some("2026-12-20T18:30:00Z")), time("late", "2026-12-20T19:00:00Z", Some("2026-12-20T20:30:00Z"))];
        let pick = |at: &str| pick_service(&times, utc(at)).map(|t| t.plan_id.as_str());
        assert_eq!(pick("2026-12-20T16:05:00Z"), Some("early"), "started recording early");
        assert_eq!(pick("2026-12-20T17:58:00Z"), Some("early"));
        assert_eq!(pick("2026-12-20T18:10:00Z"), Some("late"), "nearer the second start");
        assert_eq!(pick("2026-12-20T21:20:00Z"), Some("late"), "within an hour of its end");
    }

    #[test]
    fn a_recording_outside_every_window_matches_nothing() {
        let times = [time("a", "2026-12-20T17:00:00Z", Some("2026-12-20T18:30:00Z")), time("b", "2026-12-21T03:00:00Z", None)];
        assert!(pick_service(&times, utc("2026-12-20T15:59:00Z")).is_none());
        assert!(pick_service(&times, utc("2026-12-20T19:31:00Z")).is_none());
        // No end: taken as two hours, plus the hour after.
        assert_eq!(pick_service(&times, utc("2026-12-21T05:59:00Z")).unwrap().plan_id, "b");
        assert!(pick_service(&times, utc("2026-12-21T06:01:00Z")).is_none());
        assert!(pick_service(&[], utc("2026-12-21T06:01:00Z")).is_none());
    }

    #[test]
    fn a_recording_named_on_the_night_the_clocks_go_back_matches_the_right_service() {
        use crate::library::recorded::{local_to_instant, tests::Pacific2026, time_in_name};
        // A 1:30 am service on 1 November 2026: 1:30 happens twice; the
        // plan says the first (08:30 UTC). A later one starts at 1:30 PST.
        let times = [time("first", "2026-11-01T08:30:00Z", Some("2026-11-01T08:50:00Z")), time("second", "2026-11-01T10:40:00Z", None)];
        let named = time_in_name("2026-11-01 01-25-00.mkv").unwrap();
        let at = local_to_instant(named, &Pacific2026).unwrap();
        assert_eq!(pick_service(&times, at.with_timezone(&Utc)).unwrap().plan_id, "first");
        // And in summer, a 7 pm service is 02:00 UTC the next day.
        let summer = [time("july", "2026-07-06T02:00:00Z", Some("2026-07-06T03:30:00Z"))];
        let at = local_to_instant(time_in_name("2026-07-05 18-55-00.mp4").unwrap(), &Pacific2026).unwrap();
        assert_eq!(pick_service(&summer, at.with_timezone(&Utc)).unwrap().plan_id, "july");
    }

    /// Items as the church writes them (anonymised): the preacher is in the
    /// item text, several talks a service.
    const ITEMS: &str = r#"{"data":[
      {"type":"Item","id":"1","attributes":{"title":"Welcome","item_type":"item","sequence":1,"description":null,"html_details":null}},
      {"type":"Item","id":"2","attributes":{"title":"Joy to the World","item_type":"song","sequence":2,"description":"Key of D"}},
      {"type":"Item","id":"3","attributes":{"title":"First Sermon: Anna Example","item_type":"item","sequence":3}},
      {"type":"Item","id":"4","attributes":{"title":"Main Sermon","item_type":"item","sequence":4,"description":"Peter Sample \"The Light That Came\"","html_details":"<p>Luke&nbsp;2:1&ndash;20 &amp; <b>Isaiah 9</b></p>"}},
      {"type":"Item","id":"5","attributes":{"title":"Проповедь 1","item_type":"header","sequence":5}}
    ]}"#;

    const PEOPLE: &str = r#"{"data":[
      {"type":"PlanPerson","id":"1","attributes":{"name":"Peter Sample","team_position_name":"Main Sermon","status":"C"}},
      {"type":"PlanPerson","id":"2","attributes":{"name":"Drew Drummer","team_position_name":"Drums","status":"C"}},
      {"type":"PlanPerson","id":"3","attributes":{"name":"Olga Example","team_position_name":"Слово","status":"U"}},
      {"type":"PlanPerson","id":"4","attributes":{"name":"Declined Person","team_position_name":"Speaker","status":"D"}}
    ]}"#;

    #[test]
    fn the_context_has_the_talks_and_the_speakers_but_no_songs() {
        let items = plan_items(&serde_json::from_str(ITEMS).unwrap());
        assert_eq!(items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["Welcome", "First Sermon: Anna Example", "Main Sermon", "Проповедь 1"]);
        assert_eq!(items[2].details.as_deref(), Some("Luke 2:1&ndash;20 & Isaiah 9"));
        let people = speakers(&serde_json::from_str(PEOPLE).unwrap());
        assert_eq!(people, vec![("Main Sermon".to_string(), "Peter Sample".to_string()), ("Слово".to_string(), "Olga Example".to_string())]);

        let mut t = time("9001", "2026-12-23T03:30:00Z", None);
        t.plan_title = Some("Christmas Youth".into());
        let pacific = FixedOffset::west_opt(8 * 3600).unwrap();
        let context = plan_context(&t, &items, &people, &pacific);
        assert!(context.starts_with("Youth Service, Tuesday December 22 2026, 7:30 PM\nMain sermon speaker (scheduled in the plan's team): Peter Sample\nPlan title: Christmas Youth"), "{context}");
        assert!(context.contains("- Main Sermon: Peter Sample"));
        assert!(context.contains("- Main Sermon | Peter Sample \"The Light That Came\" | Luke 2:1"), "{context}");
        assert!(!context.contains("Joy to the World") && !context.contains("Drew"));
    }

    #[test]
    fn the_main_sermon_position_names_the_speaker() {
        let roles = |r: &[(&str, &str)]| r.iter().map(|(p, n)| (p.to_string(), n.to_string())).collect::<Vec<_>>();
        // As the church's Youth Service plans have it.
        assert_eq!(main_speaker(&roles(&[("Short Word", "Radu Turcan"), ("Main Sermon", "Andy Ivantsov")])).as_deref(), Some("Andy Ivantsov"));
        // "Main Sermon" beats an earlier, weaker match; short talks never count.
        assert_eq!(main_speaker(&roles(&[("Speaker", "Guest"), ("Main Sermon", "Pastor")])).as_deref(), Some("Pastor"));
        assert_eq!(main_speaker(&roles(&[("Short Sermon", "Youth Leader"), ("Preacher", "Pastor")])).as_deref(), Some("Pastor"));
        assert_eq!(main_speaker(&roles(&[("Проповедь", "Иван Петров")])).as_deref(), Some("Иван Петров"));
        assert_eq!(main_speaker(&roles(&[("Short Word", "Radu Turcan"), ("Word", "Someone")])), None);
        assert_eq!(main_speaker(&[]), None);
        // Declined people are already out (see `speakers`).
        let people = speakers(&serde_json::json!({"data":[
            {"type":"PlanPerson","attributes":{"name":"Declined","team_position_name":"Main Sermon","status":"D"}},
            {"type":"PlanPerson","attributes":{"name":"Stand In","team_position_name":"Preacher","status":"U"}}]}));
        assert_eq!(main_speaker(&people).as_deref(), Some("Stand In"));
    }

    #[test]
    fn speakers_scheduled_most_come_first_then_the_roster() {
        let v = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let scheduled = v(&["Stan Piddubnyy", "Andy Ivantsov", "stan piddubnyy", "Guest Speaker", "Andy Ivantsov", "Stan Piddubnyy"]);
        let roster = v(&["Yan Rudnitskiy", "Andy Ivantsov", "Aleksey Shkarin"]);
        assert_eq!(
            rank_speakers(&roster, &scheduled),
            v(&["Stan Piddubnyy", "Andy Ivantsov", "Guest Speaker", "Aleksey Shkarin", "Yan Rudnitskiy"])
        );
        assert!(rank_speakers(&[], &[]).is_empty());
        assert_eq!(main_sermon_rank("Main Sermon"), Some(0));
        assert_eq!(main_sermon_rank("Short Word"), None);
        assert_eq!(main_sermon_rank("Drums"), None);
    }

    #[tokio::test]
    async fn the_speakers_list_reads_the_roster_and_recent_plans() {
        let mock = Mock::start().await;
        mock.route(
            "/services/v2/service_types/11/team_positions?",
            200,
            r#"{"data":[{"type":"TeamPosition","id":"5","attributes":{"name":"Main Sermon"}},{"type":"TeamPosition","id":"6","attributes":{"name":"Short Word"}},{"type":"TeamPosition","id":"7","attributes":{"name":"Drums"}}]}"#,
        );
        mock.route(
            "/services/v2/service_types/11/team_positions/5/person_team_position_assignments",
            200,
            r#"{"data":[{"type":"PersonTeamPositionAssignment","id":"1"}],"included":[{"type":"Person","id":"p1","attributes":{"full_name":"Yan Rudnitskiy"}},{"type":"Person","id":"p2","attributes":{"first_name":"Peter","last_name":"Sample"}}]}"#,
        );
        mock.route("/services/v2/service_types/11/plans?", 200, r#"{"data":[{"type":"Plan","id":"9001"},{"type":"Plan","id":"9002"}]}"#);
        mock.route("/services/v2/service_types/11/plans/9001/team_members", 200, PEOPLE);
        mock.route(
            "/services/v2/service_types/11/plans/9002/team_members",
            200,
            r#"{"data":[{"type":"PlanPerson","id":"9","attributes":{"name":"Peter Sample","team_position_name":"Main Sermon","status":"C"}}]}"#,
        );
        let state = signed_in(Some("pco-access-old-0005"), Utc::now().timestamp() + 3600);
        let e = mock.endpoints();
        let lock = tokio::sync::Mutex::new(());
        let api = Api { endpoints: &e, state: &state, refresh_lock: &lock };
        // Peter twice in "Main Sermon"; Olga's "Слово" and the drummer don't
        // count, nor the declined speaker; Yan is on the roster only.
        assert_eq!(api.speakers_list("11").await.unwrap(), vec!["Peter Sample", "Yan Rudnitskiy"]);
        let paths: Vec<String> = mock.seen().into_iter().map(|s| s.path).collect();
        assert!(!paths.iter().any(|p| p.contains("/team_positions/6/") || p.contains("/team_positions/7/")), "{paths:?}");
        assert!(paths.iter().any(|p| p.contains("plans?filter=past&order=-sort_date&per_page=30")), "{paths:?}");
    }

    #[test]
    fn a_plan_without_a_sermon_is_told_apart() {
        let item = |t: &str| PlanItem { title: t.into(), description: None, details: None };
        assert!(has_sermon(Some("Pastor"), &[]));
        for title in ["Main Sermon", "Sermon & Prayer", "First Sermon: Anna", "Проповедь 1", "Message"] {
            assert!(has_sermon(None, &[item("Welcome"), item(title)]), "{title}");
        }
        // A town hall, a play, a baptism.
        assert!(!has_sermon(None, &[item("Welcome"), item("Town Hall Q&A"), item("Budget update"), item("Closing prayer")]));
        assert!(!has_sermon(None, &[]));
    }

    #[test]
    fn the_context_is_capped_on_a_character_boundary() {
        let long = PlanItem { title: "Проповедь".repeat(40), description: Some("д".repeat(400)), details: None };
        let items = vec![long; 20];
        let context = plan_context(&time("1", "2026-12-23T03:30:00Z", None), &items, &[], &FixedOffset::east_opt(0).unwrap());
        assert!(context.len() <= crate::modal::MAX_PLAN_CONTEXT);
        assert!(context.len() > crate::modal::MAX_PLAN_CONTEXT - 4);
        assert_eq!(truncate_bytes("ab", 10), "ab");
        assert_eq!(truncate_bytes("aд", 2), "a");
    }

    #[tokio::test]
    async fn finds_the_plan_of_the_chosen_service_type() {
        let mock = Mock::start().await;
        mock.route(
            "/services/v2/service_types",
            200,
            r#"{"data":[{"type":"ServiceType","id":"11","attributes":{"name":"Youth Service"}},{"type":"ServiceType","id":"12","attributes":{"name":"English Service"}}]}"#,
        );
        mock.route("/services/v2/service_types/11/plans?", 200, PLANS);
        mock.route("/services/v2/service_types/11/plans/9001/items", 200, ITEMS);
        mock.route("/services/v2/service_types/11/plans/9001/team_members", 200, PEOPLE);
        let state = signed_in(Some("pco-access-old-0005"), Utc::now().timestamp() + 3600);
        let e = mock.endpoints();
        let lock = tokio::sync::Mutex::new(());
        let api = Api { endpoints: &e, state: &state, refresh_lock: &lock };
        let at = DateTime::parse_from_rfc3339("2026-12-22T19:28:00-08:00").unwrap();

        let found = api.find_plan("11", at).await.unwrap().unwrap();
        assert_eq!((found.plan_id.as_str(), found.service_type.as_str()), ("9001", "Youth Service"));
        assert_eq!(found.starts_at, "2026-12-23T03:30:00+00:00");
        assert_eq!(found.plan_url, "https://services.planningcenteronline.com/plans/9001");
        assert!(found.context.contains("Peter Sample"));
        let paths: Vec<String> = mock.seen().into_iter().map(|s| s.path).collect();
        assert!(paths.contains(&"/services/v2/service_types/11/plans?filter=after,before&after=2026-12-21&before=2026-12-24&include=plan_times&per_page=25".to_string()), "{paths:?}");
        assert!(!paths.iter().any(|p| p.contains("/service_types/12/")), "only the chosen type");

        // The other type has nothing near; a type that's gone matches nothing.
        mock.route("/services/v2/service_types/12/plans?", 200, r#"{"data":[],"included":[]}"#);
        assert_eq!(api.find_plan("12", at).await.unwrap(), None);
        assert_eq!(api.find_plan("99", at).await.unwrap(), None);
        // A day off: nothing.
        let other_day = DateTime::parse_from_rfc3339("2026-12-25T10:00:00-08:00").unwrap();
        assert_eq!(api.find_plan("11", other_day).await.unwrap(), None);
    }

    #[tokio::test]
    async fn not_signed_in_finds_nothing_and_asks_nobody() {
        let mock = Mock::start().await;
        let state = Arc::new(tokio::sync::Mutex::new(AppState::for_test()));
        let e = mock.endpoints();
        let lock = tokio::sync::Mutex::new(());
        let api = Api { endpoints: &e, state: &state, refresh_lock: &lock };
        let at = DateTime::parse_from_rfc3339("2026-12-22T19:28:00-08:00").unwrap();
        assert_eq!(api.find_plan("11", at).await, Err(PcoError::NotSignedIn));
        assert!(mock.seen().is_empty());
    }
}
