//! The one HTTP client every provider shares (YouTube free probe, YouTube API, ESPN).

use std::sync::OnceLock;
use std::time::Duration;

/// Same browser User-Agent as `src/main/youtube.js`; YouTube serves a different page without it.
pub const BROWSER_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

/// 10 s timeout and 5 redirects match today's axios settings. No cookie store: YouTube consent is a
/// fixed header in `youtube::check_free`, and ESPN needs no cookies.
pub fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(BROWSER_UA)
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::limited(5))
            .build()
            // Startup-only: fails only if the TLS backend can't initialise, and then no provider works.
            .expect("failed to build HTTP client")
    })
}
