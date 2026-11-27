use std::time::Duration;

use ente_frame::transport::{Method, Request, Response, Transport, TransportError};

pub struct BlockingTransport {
    client: reqwest::blocking::Client,
}

impl BlockingTransport {
    pub fn new() -> Result<Self, TransportError> {
        let client = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(120))
            .user_agent("ente-frame-sim")
            .build()
            .map_err(TransportError::new)?;
        Ok(Self { client })
    }
}

impl Transport for BlockingTransport {
    fn send(&mut self, request: &Request<'_>) -> Result<Response<'_>, TransportError> {
        let mut builder = match request.method {
            Method::Get => self.client.get(request.url),
            Method::Post => self.client.post(request.url),
        };
        for (name, value) in request.headers {
            builder = builder.header(*name, *value);
        }
        if let Some(body) = request.body {
            builder = builder.body(body.to_vec());
        }
        let response = builder
            .send()
            .map_err(|error| TransportError::new(error.without_url()))?;
        Ok(Response {
            status: response.status().as_u16(),
            location: response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned),
            content_length: response.content_length(),
            body: Box::new(response),
        })
    }
}
