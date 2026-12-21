use std::{env::var, time::Duration};

use fiote::config::Secret;
use reqwest::{Client, Url, redirect::Policy};
use rmcp::{
    ErrorData, Peer, RoleClient, RoleServer, ServerHandler, ServiceExt,
    model::{
        CallToolRequestParams, CallToolResponse, ListToolsResult, PaginatedRequestParams,
        ServerCapabilities, ServerConfig, Tool,
    },
    service::RequestContext,
    transport::{
        stdio,
        streamable_http_client::{
            StreamableHttpClientTransport, StreamableHttpClientTransportConfig,
        },
    },
};

use super::MCP_PATH;

const MAX_TOKEN_BYTES: usize = 256;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

struct Proxy {
    peer: Peer<RoleClient>,
    tools: Vec<Tool>,
}

impl ServerHandler for Proxy {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_instructions("This stdio connection forwards authorized Lince tools to the running Cell. Use lince_describe first. Connection scope, permissions, receipts and revocation remain owned by that Cell.")
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tools.iter().find(|tool| tool.name == name).cloned()
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult {
            tools: self.tools.clone(),
            ..Default::default()
        })
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        self.peer
            .call_tool(request)
            .await
            .map(Into::into)
            .map_err(|_| {
                ErrorData::internal_error(
                    "The scoped Lince tool connection failed or closed.",
                    None,
                )
            })
    }
}

fn endpoint(value: &str) -> Result<String, String> {
    let url = Url::parse(value).map_err(|_| "Invalid local Lince tool endpoint.")?;
    if url.scheme() != "http"
        || url.host_str() != Some("127.0.0.1")
        || url.port().is_none()
        || url.path() != MCP_PATH
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(
            "The stdio bridge only connects to a scoped Lince endpoint on 127.0.0.1.".into(),
        );
    }
    Ok(url.to_string())
}

/// Connects stdio to the local MCP endpoint selected by the launcher.
///
/// # Errors
/// Returns a diagnostic if the endpoint or token is invalid, or if either
/// connection fails to open, serve requests, or close.
pub async fn bridge_stdio() -> Result<(), String> {
    let token =
        Secret(var("LINCE_MCP_TOKEN").map_err(|_| "A scoped Lince connection token is required.")?);
    if token.0.is_empty()
        || token.0.len() > MAX_TOKEN_BYTES
        || token.0.chars().any(char::is_control)
    {
        return Err("Invalid Lince tool connection token.".into());
    }
    if let Some(id) = std::env::var_os("LINCE_MCP_PAIRING") {
        if std::env::var_os("LINCE_MCP_URL").is_some() {
            return Err("Choose a paired client or a temporary thread URL.".into());
        }
        #[cfg(unix)]
        {
            let id = id.to_str().ok_or("Invalid MCP pairing ID.")?;
            let mut stream =
                tokio::time::timeout(CONNECT_TIMEOUT, super::paired::connect(id, &token))
                    .await
                    .map_err(|_| "Lince MCP pairing timed out.")??;
            drop(token);
            // The authenticated socket and stdio use the same MCP framing.
            // Preserve the original client's handshake, requests and cancellation.
            let (mut reader, mut writer) = stream.split();
            let (mut input, mut output) = stdio();
            return tokio::select! {
                result = tokio::io::copy(&mut input, &mut writer) => result,
                result = tokio::io::copy(&mut reader, &mut output) => result,
            }
            .map(|_| ())
            .map_err(|_| "The paired Lince connection closed.".into());
        }
        #[cfg(not(unix))]
        {
            let _ = id;
            return Err("Local MCP pairings need Unix sockets.".into());
        }
    }
    let url =
        endpoint(&var("LINCE_MCP_URL").map_err(|_| "A scoped Lince tool endpoint is required.")?)?;
    let client = Client::builder()
        .redirect(Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .build()
        .map_err(|_| "Cannot create the local tool connection.")?;
    let transport = StreamableHttpClientTransport::with_client(
        client,
        StreamableHttpClientTransportConfig::with_uri(url).auth_header(token.0.clone()),
    );
    drop(token);
    let service = ()
        .serve(transport)
        .await
        .map_err(|_| "Cannot open the scoped Lince tool connection.")?;
    let tools = service
        .list_tools(None)
        .await
        .map_err(|_| "Cannot discover Lince tools.")?
        .tools;
    let proxy = Proxy {
        peer: service.peer().clone(),
        tools,
    };
    proxy
        .serve(stdio())
        .await
        .map_err(|_| "Cannot open the stdio tool connection.")?
        .waiting()
        .await
        .map_err(|_| "The stdio tool connection stopped unexpectedly.")?;
    service
        .cancel()
        .await
        .map_err(|_| "Cannot close the local tool connection.")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bridge_never_forwards_tokens_to_remote_or_credential_urls() {
        assert!(endpoint("http://127.0.0.1:1234/mcp").is_ok());
        for url in [
            "https://example.com/mcp",
            "http://localhost:1234/mcp",
            "http://127.0.0.1:1234/other",
            "http://user@127.0.0.1:1234/mcp",
            "http://127.0.0.1:1234/mcp?key=x",
        ] {
            assert!(endpoint(url).is_err());
        }
    }
}
