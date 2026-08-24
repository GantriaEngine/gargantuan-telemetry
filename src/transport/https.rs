use std::time::Duration;

use super::{EventSink, SinkResult, encode_batch};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const MAXIMUM_RESPONSE_BYTES: u64 = 1024;
const MAXIMUM_RETRY_AFTER: Duration = Duration::from_secs(30);

pub struct HttpsSink {
    endpoint: String,
    routing_key: Option<String>,
    agent: ureq::Agent,
}

impl HttpsSink {
    pub fn new(
        endpoint: String,
        routing_key: Option<String>,
        allow_insecure_loopback: bool,
    ) -> Result<Self, ()> {
        Self::with_timeout(
            endpoint,
            routing_key,
            allow_insecure_loopback,
            REQUEST_TIMEOUT,
        )
    }

    fn with_timeout(
        endpoint: String,
        routing_key: Option<String>,
        allow_insecure_loopback: bool,
        timeout: Duration,
    ) -> Result<Self, ()> {
        let insecure_loopback =
            endpoint.starts_with("http://127.0.0.1:") || endpoint.starts_with("http://[::1]:");
        if !(endpoint.starts_with("https://")
            || cfg!(feature = "developer-http") && allow_insecure_loopback && insecure_loopback)
        {
            return Err(());
        }
        let config = ureq::Agent::config_builder()
            .https_only(!insecure_loopback)
            .max_redirects(0)
            .max_response_header_size(16 * 1024)
            .http_status_as_error(false)
            .timeout_global(Some(timeout))
            .proxy(None)
            .build();
        Ok(Self {
            endpoint,
            routing_key,
            agent: config.into(),
        })
    }
}

impl EventSink for HttpsSink {
    fn send(&mut self, events: &[Vec<u8>]) -> SinkResult {
        let Ok(body) = encode_batch(events) else {
            return SinkResult::Rejected;
        };
        let mut request = self
            .agent
            .post(&self.endpoint)
            .header("Content-Type", "application/json");
        if let Some(key) = &self.routing_key {
            request = request.header("X-Gargantuan-Routing-Key", key);
        }
        match request.send(body.as_slice()) {
            Ok(mut response) => {
                let status = response.status().as_u16();
                if status == 429 {
                    let delay = response
                        .headers()
                        .get("Retry-After")
                        .and_then(|header| header.to_str().ok())
                        .and_then(|text| text.parse::<u64>().ok())
                        .map_or(Duration::from_secs(1), Duration::from_secs)
                        .min(MAXIMUM_RETRY_AFTER);
                    return SinkResult::RetryAfter(delay);
                }
                if !(200..300).contains(&status) {
                    return if status >= 500 {
                        SinkResult::Unavailable
                    } else {
                        SinkResult::Rejected
                    };
                }
                if status == 204 {
                    return SinkResult::Accepted;
                }
                let Ok(bytes) = response
                    .body_mut()
                    .with_config()
                    .limit(MAXIMUM_RESPONSE_BYTES + 1)
                    .read_to_vec()
                else {
                    return SinkResult::Rejected;
                };
                if bytes.len() as u64 > MAXIMUM_RESPONSE_BYTES {
                    return SinkResult::Rejected;
                }
                serde_json::from_slice::<CollectorResponse>(&bytes).map_or(
                    SinkResult::Rejected,
                    |response| {
                        if response.accepted {
                            SinkResult::Accepted
                        } else {
                            SinkResult::Rejected
                        }
                    },
                )
            }
            Err(ureq::Error::StatusCode(429)) => SinkResult::RetryAfter(MAXIMUM_RETRY_AFTER),
            Err(ureq::Error::StatusCode(code)) if code >= 500 => SinkResult::Unavailable,
            Err(ureq::Error::StatusCode(_)) => SinkResult::Rejected,
            Err(_) => SinkResult::Unavailable,
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CollectorResponse {
    accepted: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "developer-http")]
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::{Mutex, MutexGuard},
        thread,
    };

    #[cfg(feature = "developer-http")]
    static HTTP_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[cfg(feature = "developer-http")]
    fn http_test_lock() -> MutexGuard<'static, ()> {
        HTTP_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[test]
    fn rejects_plain_http_in_production() {
        assert!(
            HttpsSink::new("http://example.com/v1/events/batch".to_owned(), None, false).is_err()
        );
    }

    #[cfg(feature = "developer-http")]
    fn server(response: Vec<u8>, delay: Duration) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            let mut request = Vec::new();
            let mut chunk = [0_u8; 1024];
            while let Ok(count) = stream.read(&mut chunk) {
                if count == 0 {
                    break;
                }
                request.extend_from_slice(&chunk[..count]);
                let Some(header_end) = request.windows(4).position(|window| window == b"\r\n\r\n")
                else {
                    if request.len() > 70 * 1024 {
                        break;
                    }
                    continue;
                };
                let headers = String::from_utf8_lossy(&request[..header_end]);
                let content_length = headers.lines().find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())
                        .flatten()
                });
                let chunked = headers.lines().any(|line| {
                    line.split_once(':').is_some_and(|(name, value)| {
                        name.eq_ignore_ascii_case("transfer-encoding")
                            && value.trim().eq_ignore_ascii_case("chunked")
                    })
                });
                if content_length.is_some_and(|length| request.len() >= header_end + 4 + length)
                    || chunked && request.ends_with(b"\r\n0\r\n\r\n")
                {
                    break;
                }
            }
            thread::sleep(delay);
            let _ = stream.write_all(&response);
        });
        format!("http://{address}/v1/events/batch")
    }

    #[cfg(feature = "developer-http")]
    fn send_response(status: &str, headers: &str, body: &[u8]) -> SinkResult {
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n",
            body.len()
        );
        let mut bytes = response.into_bytes();
        bytes.extend_from_slice(body);
        HttpsSink::new(server(bytes, Duration::ZERO), None, true)
            .unwrap()
            .send(&[b"{}".to_vec()])
    }

    #[cfg(feature = "developer-http")]
    #[test]
    fn handles_success_rejection_backoff_and_server_failure() {
        let _guard = http_test_lock();
        assert_eq!(
            send_response("200 OK", "", br#"{"accepted":true}"#),
            SinkResult::Accepted
        );
        assert_eq!(
            send_response("400 Bad Request", "", b""),
            SinkResult::Rejected
        );
        assert_eq!(
            send_response("429 Too Many Requests", "Retry-After: 999\r\n", b""),
            SinkResult::RetryAfter(MAXIMUM_RETRY_AFTER)
        );
        assert_eq!(
            send_response("500 Internal Server Error", "", b""),
            SinkResult::Unavailable
        );
    }

    #[cfg(feature = "developer-http")]
    #[test]
    fn rejects_redirect_malformed_oversized_and_command_responses() {
        let _guard = http_test_lock();
        assert_eq!(
            send_response("302 Found", "Location: http://127.0.0.1/elsewhere\r\n", b""),
            SinkResult::Rejected
        );
        assert_eq!(
            send_response("200 OK", "", b"not-json"),
            SinkResult::Rejected
        );
        assert_eq!(
            send_response(
                "200 OK",
                "",
                &vec![b'x'; MAXIMUM_RESPONSE_BYTES as usize + 1]
            ),
            SinkResult::Rejected
        );
        assert_eq!(
            send_response("200 OK", "", br#"{"accepted":true,"command":"run"}"#),
            SinkResult::Rejected
        );
    }

    #[cfg(feature = "developer-http")]
    #[test]
    fn timeout_and_connection_failure_are_bounded() {
        let _guard = http_test_lock();
        let endpoint = server(
            b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n".to_vec(),
            Duration::from_millis(100),
        );
        let start = std::time::Instant::now();
        let result = HttpsSink::with_timeout(endpoint, None, true, Duration::from_millis(20))
            .unwrap()
            .send(&[b"{}".to_vec()]);
        assert_eq!(result, SinkResult::Unavailable);
        assert!(start.elapsed() < Duration::from_secs(1));

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let result = HttpsSink::with_timeout(
            format!("http://{address}/v1/events/batch"),
            None,
            true,
            Duration::from_millis(100),
        )
        .unwrap()
        .send(&[b"{}".to_vec()]);
        assert_eq!(result, SinkResult::Unavailable);
    }
}
