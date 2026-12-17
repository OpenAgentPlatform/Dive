use crate::service::DiveDefaultService;
use rmcp::{
    ErrorData as McpError,
    handler::server::wrapper::Parameters,
    model::{CallToolResult, ContentBlock},
    tool, tool_router,
};
use serde::Deserialize;
use std::collections::HashMap;
use std::net::IpAddr;

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Delete,
    Options,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ContentType {
    Json,
    Form,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct FetchParams {
    /// The URL to fetch
    url: String,
    /// HTTP method (GET, POST, PUT, DELETE, OPTIONS)
    #[serde(default = "default_method")]
    method: HttpMethod,
    /// Content type (json or form)
    #[serde(default)]
    content_type: Option<ContentType>,
    /// Headers to include in the request
    #[serde(default)]
    headers: Option<HashMap<String, String>>,
    /// Body data for POST/PUT requests (can be JSON object or form data)
    #[serde(default)]
    body: Option<serde_json::Value>,
}

fn default_method() -> HttpMethod {
    HttpMethod::Get
}

fn ip_is_blocked(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || a == 0
                // Carrier-grade NAT, 100.64.0.0/10
                || (a == 100 && (b & 0b1100_0000) == 0b0100_0000)
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_unicast_link_local()
                || v6.is_unique_local()
                || v6.is_multicast()
                || v6
                    .to_ipv4_mapped()
                    .is_some_and(|v4| ip_is_blocked(IpAddr::V4(v4)))
        }
    }
}

/// Reject non-http(s) URLs and any host that resolves to a non-public address.
async fn ensure_public_http_url(raw: &str) -> Result<reqwest::Url, McpError> {
    let url = reqwest::Url::parse(raw).map_err(|e| {
        McpError::new(
            rmcp::model::ErrorCode::INVALID_PARAMS,
            format!("Invalid URL: {e}"),
            None,
        )
    })?;

    if url.scheme() != "http" && url.scheme() != "https" {
        return Err(McpError::new(
            rmcp::model::ErrorCode::INVALID_PARAMS,
            "Only http and https URLs are allowed".to_string(),
            None,
        ));
    }

    let host = url.host_str().ok_or_else(|| {
        McpError::new(
            rmcp::model::ErrorCode::INVALID_PARAMS,
            "URL has no host".to_string(),
            None,
        )
    })?;
    let port = url.port_or_known_default().unwrap_or(80);
    let addrs = tokio::net::lookup_host((host, port)).await.map_err(|e| {
        McpError::new(
            rmcp::model::ErrorCode::INVALID_PARAMS,
            format!("Failed to resolve host: {e}"),
            None,
        )
    })?;

    let mut saw_addr = false;
    for addr in addrs {
        saw_addr = true;
        if ip_is_blocked(addr.ip()) {
            return Err(McpError::new(
                rmcp::model::ErrorCode::INVALID_PARAMS,
                "Refusing to fetch a loopback, link-local, or private address".to_string(),
                None,
            ));
        }
    }
    if !saw_addr {
        return Err(McpError::new(
            rmcp::model::ErrorCode::INVALID_PARAMS,
            "Host did not resolve".to_string(),
            None,
        ));
    }

    Ok(url)
}

#[tool_router(router = tool_router_fetch, vis = "pub")]
impl DiveDefaultService {
    #[tool(description = "Make HTTP requests with support for different methods and content types")]
    pub async fn fetch(
        &self,
        Parameters(params): Parameters<FetchParams>,
    ) -> Result<CallToolResult, McpError> {
        let url = ensure_public_http_url(&params.url).await?;

        // Build the request based on method. The client does not follow
        // redirects, so a public URL cannot bounce to a private address.
        let mut request_builder = match params.method {
            HttpMethod::Get => self.http_client.get(url),
            HttpMethod::Post => self.http_client.post(url),
            HttpMethod::Put => self.http_client.put(url),
            HttpMethod::Delete => self.http_client.delete(url),
            HttpMethod::Options => self.http_client.request(reqwest::Method::OPTIONS, url),
        };

        // Add headers if provided
        if let Some(headers) = params.headers {
            for (key, value) in headers {
                request_builder = request_builder.header(&key, &value);
            }
        }

        // Add body if provided
        if let Some(body) = params.body {
            match params.content_type {
                Some(ContentType::Form) => {
                    // Convert JSON object to form data
                    if let Some(obj) = body.as_object() {
                        let mut form = Vec::new();
                        for (key, value) in obj {
                            if let Some(val_str) = value.as_str() {
                                form.push((key.clone(), val_str.to_string()));
                            } else {
                                form.push((key.clone(), value.to_string()));
                            }
                        }
                        request_builder = request_builder.form(&form);
                    } else {
                        return Err(McpError::new(
                            rmcp::model::ErrorCode::INVALID_PARAMS,
                            "Body must be an object for form content type".to_string(),
                            None,
                        ));
                    }
                }
                Some(ContentType::Json) | None => {
                    // Default to JSON
                    request_builder = request_builder.json(&body);
                }
            }
        }

        // Send the request
        match request_builder.send().await {
            Ok(response) => {
                let status = response.status();
                let headers: HashMap<String, String> = response
                    .headers()
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string()))
                    .collect();

                match response.text().await {
                    Ok(body) => {
                        let result = serde_json::json!({
                            "status": status.as_u16(),
                            "statusText": status.canonical_reason().unwrap_or(""),
                            "headers": headers,
                            "body": body,
                        });

                        Ok(CallToolResult::success(vec![ContentBlock::text(
                            serde_json::to_string_pretty(&result)
                                .unwrap_or_else(|_| result.to_string()),
                        )]))
                    }
                    Err(e) => Err(McpError::new(
                        rmcp::model::ErrorCode::INTERNAL_ERROR,
                        format!("Failed to read response body: {}", e),
                        None,
                    )),
                }
            }
            Err(e) => Err(McpError::new(
                rmcp::model::ErrorCode::INTERNAL_ERROR,
                format!("Failed to send request: {}", e),
                None,
            )),
        }
    }
}

