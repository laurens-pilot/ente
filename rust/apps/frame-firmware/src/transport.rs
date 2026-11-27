use std::io::{self, Read};
use std::time::{Duration, Instant};

use ente_frame::transport::{Method, Request, Response, Transport, TransportError};
use esp_idf_svc::http::Method as HttpMethod;
use esp_idf_svc::http::client::{Configuration, EspHttpConnection, FollowRedirectsPolicy};
use esp_idf_svc::sys::esp_crt_bundle_attach;
use log::info;

const USER_AGENT: &str = "EnteFrame/0.1 (ESP32-S3)";
const TIMEOUT: Duration = Duration::from_secs(30);
const RECEIVE_BUFFER_BYTES: usize = 4096;
const SEND_BUFFER_BYTES: usize = 4096;

pub struct EspTransport {
    api_origin: String,
    connection: Option<EspHttpConnection>,
}

impl EspTransport {
    pub fn new(api_origin: &str) -> Self {
        Self {
            api_origin: api_origin.trim_end_matches('/').to_owned(),
            connection: None,
        }
    }
}

impl Transport for EspTransport {
    fn send(&mut self, request: &Request<'_>) -> Result<Response<'_>, TransportError> {
        let started = Instant::now();
        drop(self.connection.take());
        let connection = self.connection.insert(
            EspHttpConnection::new(&Configuration {
                buffer_size: Some(RECEIVE_BUFFER_BYTES),
                buffer_size_tx: Some(SEND_BUFFER_BYTES),
                timeout: Some(TIMEOUT),
                follow_redirects_policy: FollowRedirectsPolicy::FollowNone,
                crt_bundle_attach: Some(esp_crt_bundle_attach),
                ..Default::default()
            })
            .map_err(TransportError::new)?,
        );
        let body_length = request.body.map(|body| body.len().to_string());
        let mut headers = vec![("User-Agent", USER_AGENT)];
        headers.extend_from_slice(request.headers);
        if let Some(length) = &body_length {
            headers.push(("Content-Length", length));
        }
        connection
            .initiate_request(http_method(request.method), request.url, &headers)
            .map_err(TransportError::new)?;
        if let Some(body) = request.body {
            connection.write_all(body).map_err(TransportError::new)?;
        }
        connection
            .initiate_response()
            .map_err(TransportError::new)?;
        let status = connection.status();
        let location = connection.header("Location").map(str::to_owned);
        let content_length = connection
            .header("Content-Length")
            .and_then(|length| length.parse().ok());
        info!(
            "{:?} {} -> {status} in {} ms",
            request.method,
            loggable(request.url, &self.api_origin),
            started.elapsed().as_millis()
        );
        Ok(Response {
            status,
            location,
            content_length,
            body: Box::new(Body(connection)),
        })
    }
}

struct Body<'a>(&'a mut EspHttpConnection);

impl Read for Body<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.read(buffer).map_err(io::Error::other)
    }
}

fn http_method(method: Method) -> HttpMethod {
    match method {
        Method::Get => HttpMethod::Get,
        Method::Post => HttpMethod::Post,
    }
}

fn loggable<'a>(url: &'a str, api_origin: &str) -> &'a str {
    let without_query = url.split(['?', '#']).next().unwrap_or(url);
    if without_query.starts_with(api_origin) {
        return without_query;
    }
    let after_scheme = without_query
        .split_once("://")
        .map_or(without_query, |(_, rest)| rest);
    after_scheme.split('/').next().unwrap_or(after_scheme)
}
