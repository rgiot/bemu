use std::time::{Duration, Instant};

use ureq::Agent;

/// A polite delay between two requests to demozoo (keeps us far from any ban).
const REQUEST_INTERVAL: Duration = Duration::from_millis(800);

/// The maximum size of a downloaded file (a demo is a disc image or a small zip).
const MAX_DOWNLOAD: usize = 64 * 1024 * 1024;

/// A rate-limited HTTP client for demozoo.org (one request at a time).
pub struct Http {
    agent: Agent,
    last: Option<Instant>,
}

impl Http {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(20))
            .user_agent("bemu-demozoo (https://github.com/rgiot/cpc-emulator)")
            .redirects(0)
            .try_proxy_from_env(false)
            .build();
        Self { agent, last: None }
    }

    /// Wait enough since the last request, then remember this one.
    fn throttle(&mut self) {
        if let Some(last) = self.last {
            let elapsed = last.elapsed();
            if elapsed < REQUEST_INTERVAL {
                std::thread::sleep(REQUEST_INTERVAL - elapsed);
            }
        }
        self.last = Some(Instant::now());
    }

    /// GET `url`, following a few redirections. Returns the final URL and the body.
    pub fn get(&mut self, url: &str) -> Result<(String, Vec<u8>), String> {
        self.throttle();
        let mut url = url.to_owned();
        for _ in 0..8 {
            let response = self
                .agent
                .get(&url)
                .call()
                .map_err(|e| format!("{url}: {e}"))?;
            if (300..400).contains(&response.status()) {
                let location = response
                    .header("location")
                    .ok_or_else(|| format!("{url}: redirected nowhere"))?;
                url = if location.starts_with('/') {
                    let origin_end = url.find("://").map_or(0, |at| at + 3);
                    let host_end = url[origin_end..]
                        .find('/')
                        .map_or(url.len(), |at| origin_end + at);
                    format!("{}{location}", &url[..host_end])
                } else {
                    location.to_owned()
                };
                continue;
            }
            let mut body = Vec::new();
            let final_url = response.get_url().to_owned();
            let mut reader = response.into_reader();
            let mut buf = [0u8; 8192];
            loop {
                if body.len() >= MAX_DOWNLOAD {
                    return Err(format!("{url}: too large"));
                }
                let n = reader.read(&mut buf).map_err(|e| format!("{url}: {e}"))?;
                if n == 0 {
                    break;
                }
                body.extend_from_slice(&buf[..n]);
            }
            return Ok((final_url, body));
        }
        Err(format!("{url}: too many redirections"))
    }

    /// GET `url` as text.
    pub fn text(&mut self, url: &str) -> Result<String, String> {
        let (_, body) = self.get(url)?;
        String::from_utf8(body).map_err(|e| e.to_string())
    }
}

impl Default for Http {
    fn default() -> Self {
        Self::new()
    }
}
