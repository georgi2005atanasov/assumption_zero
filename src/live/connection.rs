//! WebSocket setup, stream URLs, and request signing.

use super::endpoints;
use anyhow::{Context, Result};
use base64::Engine;
use ed25519_dalek::{Signer, SigningKey};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::net::TcpStream;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async_with_config,
    tungstenite::{client::IntoClientRequest, protocol::WebSocketConfig},
};

pub type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
pub fn required(key: &str) -> Result<String> {
    std::env::var(key).with_context(|| format!("{key} is required"))
}

pub(super) fn millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis()
}

pub async fn connect(url: &str, key: Option<&str>) -> Result<Socket> {
    let mut req = url.into_client_request()?;
    if let Some(key) = key {
        req.headers_mut().insert("X-MBX-APIKEY", key.parse()?);
    }
    let config = WebSocketConfig::default()
        .max_message_size(Some(1024 * 1024))
        .max_frame_size(Some(1024 * 1024));
    Ok(connect_async_with_config(req, Some(config), true).await?.0)
}

pub fn stream_url(symbols: &[String]) -> String {
    format!(
        "{}{}",
        std::env::var("BINANCE_SBE_URL").unwrap_or_else(|_| endpoints::SBE.into()),
        symbols
            .iter()
            .flat_map(|s| [
                format!("{}@depth", s.to_lowercase()),
                format!("{}@bestBidAsk", s.to_lowercase()),
                format!("{}@trade", s.to_lowercase())
            ])
            .collect::<Vec<_>>()
            .join("/")
    )
}

pub fn sign(key: &SigningKey, payload: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(key.sign(payload.as_bytes()).to_bytes())
}
