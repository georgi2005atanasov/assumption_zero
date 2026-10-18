//! Live market and account stream coordination and resynchronization.

use super::{
    account::{account_events, drain},
    bootstrap::Bootstrap,
    connection::{connect, millis, sign, stream_url},
};
use crate::{
    domain::Config,
    feed::{Feed, text_message},
    runtime::{Ledger, Runtime},
};
use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

pub async fn normal(log: bool) -> Result<()> {
    let boot = Bootstrap::new()?;
    let instruments = boot.instruments().await?;
    let mut assets = Vec::new();
    for i in &instruments {
        for a in [&i.base, &i.quote] {
            if !assets.contains(a) {
                assets.push(a.clone());
            }
        }
    }
    let ledger = Ledger::new(assets);
    let runtimes = instruments
        .iter()
        .cloned()
        .map(|i| Runtime::new(i, Config::default(), &ledger, 0, 10_000, 0, false))
        .collect();
    let mut feed = Feed::new(ledger, runtimes, false, log);
    let account_url = std::env::var("BINANCE_ACCOUNT_URL")
        .unwrap_or_else(|_| "wss://ws-api.testnet.binance.vision/ws-api/v3".into());
    let mut socket = connect(&account_url, None).await?;
    let time = millis();
    let signature = sign(
        &boot.signer,
        &format!("apiKey={}&timestamp={time}", boot.key),
    );
    socket
        .send(Message::Text(
            json!({
                "id": 1,
                "method": "userDataStream.subscribe.signature",
                "params": {
                    "apiKey": boot.key,
                    "timestamp": time as u64,
                    "signature": signature
                }
            })
            .to_string()
            .into(),
        ))
        .await?;
    let response = socket
        .next()
        .await
        .context("account subscription closed")??;
    anyhow::ensure!(response.is_text(), "non-text subscription response");
    let v: Value = serde_json::from_slice(&response.into_data())?;
    anyhow::ensure!(v["status"] == 200, "account subscription failed");
    let (tx, mut rx) = mpsc::channel(8192);
    let fault = Arc::new(AtomicBool::new(false));
    let task_fault = fault.clone();
    let assets = feed.ledger.assets.clone();
    let account_task = tokio::spawn(async move {
        let result: Result<()> = async {
            while let Some(message) = socket.next().await {
                let message = message?;
                match message {
                    Message::Text(t) => {
                        let v = serde_json::from_str(&t)?;
                        for e in account_events(&v, &assets, &instruments)? {
                            tx.try_send(e).context("account queue overflow")?;
                        }
                    }
                    Message::Ping(_) | Message::Pong(_) => (),
                    _ => anyhow::bail!("account socket closed or unexpected format"),
                }
            }
            anyhow::bail!("account socket ended")
        }
        .await;
        if result.is_err() {
            task_fault.store(true, Ordering::Release);
        }
    });
    let mut first = true;
    let result = async {
        loop {
            feed.ledger.ready = false;
            boot.account(&mut feed, first).await?;
            first = false;
            let names = feed
                .runtimes
                .iter()
                .map(|r| r.instrument.symbol.clone())
                .collect::<Vec<_>>();
            let mut market = connect(&stream_url(&names), Some(&boot.key)).await?;
            boot.books(&mut feed).await?;
            let result: Result<()> = async {
                loop {
                    tokio::select! {
                        _ = tokio::signal::ctrl_c() => return Ok(()),
                        next = market.next() => {
                            let msg = next.context("market socket ended")??;
                            match msg {
                                Message::Binary(b) => {
                                    drain(&mut feed, &mut rx, &fault)?;
                                    feed.binary(&b)?;
                                },
                                Message::Text(t) => text_message(t.as_bytes(), log)?,
                                Message::Ping(_) | Message::Pong(_) => (),
                                _ => anyhow::bail!("market socket closed")
                            }
                        }
                    }
                }
            }
            .await;
            match result {
                Ok(()) => return Ok(()),
                Err(e) => {
                    feed.ledger.ready = false;
                    for r in &mut feed.runtimes {
                        r.invalidate();
                    }
                    if fault.load(Ordering::Acquire) {
                        return Err(e);
                    }
                    eprintln!("Market feed resynchronizing: {e}");
                    tokio::select! {
                        _ = tokio::signal::ctrl_c() => return Ok(()),
                        _ = tokio::time::sleep(std::time::Duration::from_secs(1)) => ()
                    }
                }
            }
        }
    }
    .await;
    account_task.abort();
    let _ = account_task.await;
    result
}
