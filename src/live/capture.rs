//! Bounded recording queue and PostgreSQL writer lifecycle.

use super::{
    connection::{connect, required, stream_url},
    postgres::{DEFAULT_PG_CONNECTION, pg_settings, pg_tls},
};
use crate::{feed::text_message, metrics::ticks, state::symbols};
use anyhow::{Context, Result};
use futures_util::StreamExt;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

pub async fn capture(log: bool) -> Result<()> {
    let (config, trust_certificate) = pg_settings(
        &std::env::var("PG_CONNECTION")
            .ok()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| DEFAULT_PG_CONNECTION.to_owned()),
    )?;
    let (client, connection) = config.connect(pg_tls(trust_certificate)?).await?;
    let pg_task = tokio::spawn(connection);
    let statement = client.prepare(
        "INSERT INTO recorded_messages (recording_id,sequence_number,elapsed_ns,message_type,payload) VALUES ($1,$2,$3,$4,$5)"
    ).await?;
    let (tx, mut rx) = mpsc::channel::<(uuid::Uuid, i64, i64, Vec<u8>)>(8192);
    let writer = tokio::spawn(async move {
        while let Some((id, seq, time, payload)) = rx.recv().await {
            client
                .execute(&statement, &[&id, &seq, &time, &1i16, &payload])
                .await?;
        }
        Ok::<(), tokio_postgres::Error>(())
    });
    let result: Result<()> = async {
        let key = required("BINANCE_API_KEY")?;
        let mut socket = connect(&stream_url(&symbols()), Some(&key)).await?;
        let origin = ticks();
        let id = uuid::Uuid::new_v4();
        let mut seq = 0i64;
        println!("Recording {id}");
        loop {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => break,
                next = socket.next() => {
                    match next.context("capture socket ended")?? {
                        Message::Binary(b) => {
                            seq += 1;
                            tx.try_send((id, seq, ticks() - origin, b.to_vec()))
                                .context("recording queue full or writer failed")?;
                        },
                        Message::Text(t) => text_message(t.as_bytes(), log)?,
                        Message::Ping(_) | Message::Pong(_) => (),
                        _ => anyhow::bail!("capture socket closed")
                    }
                }
            }
        }
        Ok(())
    }
    .await;
    drop(tx);
    let written = writer.await?;
    pg_task.abort();
    written?;
    result
}
