// Geocoding: a place's address to a point, by a Nominatim-compatible search
// (`$WAYMARK_GEOCODER_URL`, default OpenStreetMap's public instance). Called
// only when a place is saved, never on page views; the stored point is the
// cache. Its usage policy (https://operations.osmfoundation.org/policies/nominatim/):
// at most one request a second, an identifying User-Agent (with
// `$WAYMARK_CONTACT`, an email or URL, when set), and credit for the data.
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use tokio::sync::Mutex;
use tokio::time::Instant;

pub const NOMINATIM: &str = "https://nominatim.openstreetmap.org";

// The most matches offered to pick from.
const LIMIT: &str = "5";

// One match: a point and what it's called ("Tesco, Sandes Avenue, Kendal…").
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub lat: f64,
    pub lon: f64,
    pub name: String,
}

#[derive(Clone)]
pub struct Geocoder {
    pub(super) client: reqwest::Client,
    pub(super) url: String,
    // When the last request was answered, so the next waits its turn. Held across
    // the request, so requests also go one at a time.
    // ponytail: one process-wide queue; a slow geocoder stalls every save
    // with an address (bounded by the timeout). Fine for one user.
    pub(super) last: Arc<Mutex<Option<Instant>>>,
    pub(super) gap: Duration,
}

impl Geocoder {
    // `url` is the service's base (`https://nominatim.openstreetmap.org`);
    // `gap` the least time between requests (a second, by policy).
    pub fn new(url: &str, contact: Option<&str>, gap: Duration) -> Result<Self, reqwest::Error> {
        let mut agent = format!(
            "Waymark/{} (+https://github.com/thombruce/waymark)",
            env!("CARGO_PKG_VERSION")
        );
        if let Some(contact) = contact.map(str::trim).filter(|c| !c.is_empty()) {
            agent = format!("{agent} {contact}");
        }
        let client = reqwest::Client::builder()
            .user_agent(agent)
            .timeout(Duration::from_secs(5))
            .build()?;
        Ok(Self {
            client,
            url: url.trim_end_matches('/').to_owned(),
            last: Arc::new(Mutex::new(None)),
            gap,
        })
    }

    // From the environment: Nominatim unless `$WAYMARK_GEOCODER_URL` says
    // otherwise, a second apart.
    pub fn from_env() -> Result<Self, reqwest::Error> {
        let url = std::env::var("WAYMARK_GEOCODER_URL")
            .ok()
            .filter(|url| !url.trim().is_empty())
            .unwrap_or_else(|| NOMINATIM.to_owned());
        let contact = std::env::var("WAYMARK_CONTACT").ok();
        Self::new(&url, contact.as_deref(), Duration::from_secs(1))
    }

    // The address's matches, best first (none is an empty list); an error
    // if the service couldn't be asked or answered nonsense.
    pub async fn search(&self, address: &str) -> Result<Vec<Found>, reqwest::Error> {
        let mut last = self.last.lock().await;
        if let Some(wait) = last
            .and_then(|at| at.checked_add(self.gap))
            .and_then(|next| next.checked_duration_since(Instant::now()))
        {
            tokio::time::sleep(wait).await;
        }
        let request = async {
            self.client
                .get(format!("{}/search", self.url))
                .query(&[("q", address), ("format", "jsonv2"), ("limit", LIMIT)])
                .send()
                .await?
                .error_for_status()?
                .json::<Vec<Hit>>()
                .await
        };
        // Stamped before (a request cancelled mid-flight still counts) and
        // after: the next one waits a gap after this one's answer.
        *last = Some(Instant::now());
        let results = request.await;
        *last = Some(Instant::now());
        drop(last);
        Ok(results?.into_iter().filter_map(Hit::found).collect())
    }
}

// A Nominatim result, as much as Waymark reads: its point (as strings) and
// display name.
#[derive(Deserialize)]
struct Hit {
    lat: String,
    lon: String,
    display_name: String,
}

impl Hit {
    // A real point, or None (skipped).
    fn found(self) -> Option<Found> {
        let (lat, lon) = point(&self.lat, &self.lon)?;
        Some(Found {
            lat,
            lon,
            name: self.display_name,
        })
    }
}

// A latitude and longitude, if both parse and are on the globe. (Also used
// for a pick posted back from the "which one?" page.)
pub fn point(lat: &str, lon: &str) -> Option<(f64, f64)> {
    let lat: f64 = lat.trim().parse().ok()?;
    let lon: f64 = lon.trim().parse().ok()?;
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then_some((lat, lon))
}

#[cfg(test)]
#[allow(clippy::panic_in_result_fn)]
mod tests {
    use std::time::Duration;

    use axum::Router;
    use axum::routing::get;

    use super::{Found, Geocoder, point};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn points_must_be_on_the_globe() {
        assert_eq!(point("54.3", "-2.7"), Some((54.3, -2.7)));
        assert_eq!(point(" -90 ", "180"), Some((-90.0, 180.0)));
        for (lat, lon) in [
            ("91", "0"),
            ("0", "-181"),
            ("NaN", "0"),
            ("inf", "0"),
            ("", "0"),
            ("x", "0"),
        ] {
            assert_eq!(point(lat, lon), None, "{lat},{lon}");
        }
    }

    #[tokio::test]
    async fn requests_wait_their_turn() -> TestResult {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        let app = Router::new().route(
            "/search",
            get(|| async { r#"[{"lat":"54.3","lon":"-2.7","display_name":"Kendal"},{"lat":"x","lon":"0","display_name":"Bad"}]"# }),
        );
        tokio::spawn(async move { axum::serve(listener, app).await });
        let geocoder = Geocoder::new(&url, None, Duration::from_millis(200))?;
        let start = tokio::time::Instant::now();
        let first = geocoder.search("Kendal").await?;
        geocoder.search("Kendal").await?;
        assert!(start.elapsed() >= Duration::from_millis(200));
        // The unparseable result is skipped.
        assert_eq!(
            first,
            [Found {
                lat: 54.3,
                lon: -2.7,
                name: "Kendal".to_owned()
            }]
        );
        Ok(())
    }
}
