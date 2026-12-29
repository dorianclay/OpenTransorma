//! The one way lookup and Last.fm talk to the network ([`Http`]): a plain HTTPS `GET`, or
//! a `POST` of a form, so tests can point it at a local mock server and see every request.

use std::sync::Arc;
use std::time::Duration;

/// The User-Agent every request carries: the app, its version and its repository,
/// as MusicBrainz asks. No contact details of the user's.
pub fn user_agent() -> String {
    format!(
        "OpenTransorma/{} ( https://github.com/dorianclay/OpenTransorma )",
        crate::version()
    )
}

/// The largest response read: big enough for a 16 MB cover, so nothing larger is ever
/// held in memory.
pub const MAX_BODY_BYTES: u64 = 17 * 1024 * 1024;

/// An answer, whatever its status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    /// `Retry-After`, in seconds, when the server sent one.
    pub retry_after: Option<u64>,
    pub body: Vec<u8>,
}

/// No usable answer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NetError {
    /// Offline, the name didn't resolve, a timeout, a broken connection.
    #[error("{0}")]
    Unreachable(String),
    /// The answer was larger than [`MAX_BODY_BYTES`].
    #[error("the answer was too large")]
    TooLarge,
}

pub trait Http: Send + Sync {
    /// A `GET` with extra headers (only Discogs' `Authorization`).
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<HttpResponse, NetError>;

    /// A `POST` of an already encoded form (Last.fm). It isn't redirected: the form holds
    /// the user's key and session, meant for that address alone.
    fn post_form(&self, url: &str, form: &str) -> Result<HttpResponse, NetError>;
}

/// [`Http`] over `ureq`: rustls with the ring provider and Mozilla's roots, 20-second
/// timeouts, redirects followed without ever forwarding `Authorization`.
pub struct UreqHttp {
    agent: ureq::Agent,
}

impl UreqHttp {
    /// The agent the app uses, with the system's proxy settings from the environment.
    pub fn new() -> Self {
        Self::build(true)
    }

    /// No proxy, for tests talking to a server on this machine.
    pub fn without_proxy() -> Self {
        Self::build(false)
    }

    fn build(env_proxy: bool) -> Self {
        // rustls 0.23.48 deprecated ring's provider for lacking post-quantum key exchange.
        // ring is what the app's updater already builds with; aws-lc-rs would add a large
        // C build on every OS for public metadata that needs no long-term secrecy.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let tls = ureq::tls::TlsConfig::builder()
            .unversioned_rustls_crypto_provider(Arc::new(provider))
            .build();
        let mut config = ureq::Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            .user_agent(user_agent())
            .timeout_global(Some(Duration::from_secs(20)))
            .max_redirects(5);
        if !env_proxy {
            config = config.proxy(None);
        }
        Self {
            agent: config.build().new_agent(),
        }
    }
}

impl Default for UreqHttp {
    fn default() -> Self {
        Self::new()
    }
}

impl Http for UreqHttp {
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<HttpResponse, NetError> {
        let mut request = self.agent.get(url);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        // The error says what failed without the URL's query (which holds the Tags
        // asked about) or any header.
        read(request.call().map_err(net_error)?)
    }

    fn post_form(&self, url: &str, form: &str) -> Result<HttpResponse, NetError> {
        let response = self
            .agent
            .post(url)
            .config()
            .max_redirects(0)
            .max_redirects_will_error(false)
            .build()
            .content_type("application/x-www-form-urlencoded")
            .send(form)
            .map_err(net_error)?;
        read(response)
    }
}

fn read(mut response: ureq::http::Response<ureq::Body>) -> Result<HttpResponse, NetError> {
    let status = response.status().as_u16();
    let retry_after = response
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse().ok());
    let body = response
        .body_mut()
        .with_config()
        .limit(MAX_BODY_BYTES)
        .read_to_vec()
        .map_err(net_error)?;
    Ok(HttpResponse {
        status,
        retry_after,
        body,
    })
}

fn net_error(e: ureq::Error) -> NetError {
    NetError::Unreachable(match e {
        ureq::Error::Io(io) => format!("network error ({:?})", io.kind()),
        ureq::Error::Timeout(_) => "timed out".into(),
        ureq::Error::HostNotFound => "host not found".into(),
        ureq::Error::ConnectionFailed => "connection failed".into(),
        ureq::Error::BodyExceedsLimit(_) => return NetError::TooLarge,
        _ => "request failed".into(),
    })
}
