//! Bounded outbound messages and WebSocket application-frame filtering.

use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

pub(super) type Out = (Value, Option<oneshot::Sender<()>>);
pub(super) fn queue(tx: &mpsc::Sender<Out>, p: Value) -> Result<()> {
    tx.try_send((p, None))
        .map_err(|_| anyhow::anyhow!("outbound queue closed or full"))
}

#[derive(Clone, Copy)]
pub(super) enum ExchangeChannel {
    Orders,
    Market,
}

impl ExchangeChannel {
    fn name(self) -> &'static str {
        match self {
            Self::Orders => "orders",
            Self::Market => "market",
        }
    }
}

/// Only application messages reach the JSON/SBE decoders. Tungstenite handles
/// ping replies while the stream continues to be polled; keep-alives carry no
/// trading events and must not advance any application counters or watermarks.
pub(super) async fn next_application_message<S>(
    stream: &mut S,
    channel: ExchangeChannel,
) -> Result<tokio_tungstenite::tungstenite::Bytes>
where
    S: futures_util::Stream<
            Item = std::result::Result<Message, tokio_tungstenite::tungstenite::Error>,
        > + Unpin,
{
    loop {
        let message = stream
            .next()
            .await
            .with_context(|| {
                format!(
                    "{} WebSocket ended before session completion",
                    channel.name()
                )
            })?
            .with_context(|| format!("{} WebSocket receive failed", channel.name()))?;
        match (channel, message) {
            (_, Message::Ping(_) | Message::Pong(_)) => continue,
            (_, Message::Close(frame)) => bail!(
                "{} WebSocket closed before session completion: {frame:?}",
                channel.name()
            ),
            (ExchangeChannel::Orders, Message::Text(text)) => return Ok(text.into()),
            (ExchangeChannel::Market, Message::Binary(bytes)) => return Ok(bytes),
            _ => bail!(
                "unexpected application message type on {} WebSocket",
                channel.name()
            ),
        }
    }
}
