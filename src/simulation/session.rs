//! Exchange handshake, market/report coordination, and session completion.

use super::{
    protocol::Packet,
    report::{cpu, decimal, rss, state, summary},
    trader::Trader,
    transport::{ExchangeChannel, Out, next_application_message, queue},
};
use crate::{
    domain::{Config, Instrument},
    feed::Feed,
    metrics::ticks,
    runtime::{Ledger, Runtime},
};
use anyhow::{Context, Result, bail, ensure};
use futures_util::{SinkExt, StreamExt};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use sha2::Digest;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::{connect_async, tungstenite::Message};

const CAPACITY: usize = 8192;

fn commands(t: &mut Trader, step: i64) -> Value {
    json!({"kind": "commands","step": step,"commands": std::mem::take(&mut t.outbox)})
}

pub async fn run() -> Result<()> {
    let measure = std::env::var("SIM_MEASURE").unwrap_or_default() != "false";
    let url = std::env::var("SIM_EXCHANGE_URL")?;
    let output = std::env::var("SIM_OUTPUT")?;
    let (mut os, _) = connect_async(format!("{url}/orders")).await?;
    if let tokio_tungstenite::MaybeTlsStream::Plain(tcp) = os.get_ref() {
        tcp.set_nodelay(true)?;
    }
    let hello: Packet =
        serde_json::from_slice(&next_application_message(&mut os, ExchangeChannel::Orders).await?)
            .context("invalid JSON in exchange manifest")?;
    ensure!(hello.kind == "hello", "expected manifest handshake");
    let m = hello.manifest.context("manifest missing")?;
    ensure!(m.version == 1, "protocol version mismatch");
    let mut ledger = Ledger::new(m.assets.clone());
    ledger.begin(decimal(&m.fee)?);
    for (i, x) in m.initial_free.iter().enumerate() {
        ledger.set_balance(i, decimal(x)?, Decimal::ZERO);
    }
    ledger.ready = true;
    let mut rs = vec![];
    for spec in &m.instruments {
        let i = Instrument {
            id: spec.id,
            symbol: spec.symbol.clone(),
            base: spec.symbol.trim_end_matches("USDT").into(),
            quote: "USDT".into(),
            tick: decimal(&spec.tick)?,
            step: decimal(&spec.step)?,
            min_qty: decimal(&spec.step)?,
            max_qty: Decimal::from(1000000),
            min_notional: Decimal::ZERO,
            min_price: Decimal::ZERO,
            max_price: Decimal::MAX,
        };
        let c = Config::default();
        let target = i.quantity_units(Decimal::from(100));
        let mut r = Runtime::new(
            i,
            c,
            &ledger,
            target,
            target + c.base_quantity * 10,
            0,
            true,
        );
        r.balance_changed(&mut ledger, None);
        rs.push(r);
    }
    let mut feed = Feed::new(ledger, rs, true, false);
    feed.simulation_decisions = Some(vec![]);
    let mut trader = Trader::new(m.instruments.len());
    let frame_capacity = if measure { m.frames - m.warmup } else { 0 };
    let event_capacity = if measure { m.frames } else { 0 };
    let mut processing = Vec::with_capacity(frame_capacity);
    let mut applications = Vec::with_capacity(event_capacity);
    let mut delivery = Vec::with_capacity(event_capacity);
    let mut processing_starts = Vec::with_capacity(frame_capacity);
    let mut application_starts = Vec::with_capacity(event_capacity);
    let mut delivery_starts = Vec::with_capacity(event_capacity);
    trader.response_times.reserve_exact(event_capacity);
    trader.response_starts.reserve_exact(event_capacity);
    let (sink, stream) = os.split();
    let (tx, mut outbound) = mpsc::channel::<Out>(CAPACITY);
    let (report_tx, mut reports) = mpsc::channel::<Result<Packet>>(CAPACITY);
    let mut writer = tokio::spawn(async move {
        let mut sink = sink;
        while let Some((p, done)) = outbound.recv().await {
            sink.send(Message::Text(serde_json::to_string(&p)?.into()))
                .await?;
            if let Some(done) = done {
                let _ = done.send(());
            }
        }
        Ok::<_, anyhow::Error>(())
    });
    let reader = tokio::spawn(async move {
        let mut stream = stream;
        loop {
            let packet = next_application_message(&mut stream, ExchangeChannel::Orders)
                .await
                .and_then(|data| {
                    let p = serde_json::from_slice::<Packet>(&data)
                        .context("invalid JSON in execution report")?;
                    ensure!(p.kind == "reports", "unexpected exchange response");
                    Ok(p)
                });
            let failed = packet.is_err();
            if report_tx.try_send(packet).is_err() {
                return Err(anyhow::anyhow!("inbound report queue closed or full"));
            }
            if failed {
                return Ok::<_, anyhow::Error>(());
            }
        }
    });
    let (market, _) = connect_async(format!("{url}/market")).await?;
    if let tokio_tungstenite::MaybeTlsStream::Plain(tcp) = market.get_ref() {
        tcp.set_nodelay(true)?;
    }
    let (_, mut market) = market.split();
    let (market_tx, mut markets) = mpsc::channel::<Result<Vec<u8>>>(CAPACITY);
    let market_reader = tokio::spawn(async move {
        loop {
            let value = next_application_message(&mut market, ExchangeChannel::Market)
                .await
                .map(|bytes| bytes.to_vec());
            let failed = value.is_err();
            if market_tx.try_send(value).is_err() {
                return Err(anyhow::anyhow!("market queue closed or full"));
            }
            if failed {
                return Ok::<_, anyhow::Error>(());
            }
        }
    });
    let started = std::time::Instant::now();
    let mut frames = 0usize;
    let (mut cpu_start, mut measured_start, mut last_market) = (0, 0, 0);
    let (mut measured_end, mut cpu_end, mut allocated_end) = (0, 0, 0);
    let mut allocated_start = 0;
    let mut finishing = false;
    let mut schedule_start = None;
    let mut schedule_end = None;
    let mut work_start = [0i64; 8];
    let mut work_end = [0i64; 8];
    let mut readiness = vec![[0u64; 4]; m.instruments.len()];
    let mut high = [0usize; 3];
    let mut held = None;
    let result: Result<Value> = async {
        loop {
            trader.measure = measure && !finishing && frames >= m.warmup;
            high[0] = high[0].max(markets.len());
            high[1] = high[1].max(reports.len());
            high[2] = high[2].max(CAPACITY - tx.capacity());
            if m.mode == "async" {
                while let Ok(p) = reports.try_recv() {
                    for e in p?.events.unwrap_or_default() {
                        let t = ticks();
                        let sent = e.server_ticks;
                        trader.apply(e, &mut feed, finishing)?;
                        if measure && !finishing && frames >= m.warmup {
                            application_starts.push(t); delivery_starts.push(sent);
                            applications.push(ticks() - t);
                            delivery.push(ticks() - sent);
                        }
                    }
                }
                if !finishing && !trader.outbox.is_empty() {
                    let p = commands(&mut trader, frames as i64);
                    queue(&tx, p)?;
                }
            }
            if held.is_none() {
                tokio::select! {
                    value = markets.recv() => {
                        held = Some(value.context("market connection closed")??);
                    },
                    p = reports.recv(), if m.mode == "async" => {
                        for e in p.context("report connection closed")??.events.unwrap_or_default() {
                            let t = ticks();
                            let sent = e.server_ticks;
                            trader.apply(e, &mut feed, finishing)?;
                            if measure && !finishing && frames >= m.warmup {
                                application_starts.push(t); delivery_starts.push(sent);
                                applications.push(ticks() - t);
                                delivery.push(ticks() - sent);
                            }
                        }
                        continue;
                    },
                    r = &mut writer => { r??; bail!("order writer stopped"); },
                    _ = tokio::signal::ctrl_c() => bail!("simulation interrupted"),
                }
            }
            let data = held.as_ref().unwrap();
            ensure!(data.len() >= 24, "short market envelope");
            let step = i64::from_le_bytes(data[0..8].try_into()?);
            let watermark = i64::from_le_bytes(data[8..16].try_into()?);
            if step == 0 {
                finishing = true;
                trader.measure = false;
                measured_end = ticks();
                cpu_end = cpu();
                allocated_end = crate::metrics::allocated();
                schedule_end=Some(crate::metrics::scheduling::capture());
                work_end=trader.work();
            }
            if m.mode == "deterministic" || step == -1 {
                while trader.sequence < watermark {
                    let p = tokio::time::timeout(std::time::Duration::from_secs(30), reports.recv())
                        .await.context("execution watermark timed out")?
                        .context("missing report watermark")??;
                    for e in p.events.unwrap_or_default() {
                        trader.apply(e, &mut feed, finishing)?;
                    }
                }
            }
            if step == -1 {
                trader.settled(&feed)?;
                let (done, wait) = oneshot::channel();
                tx.send((json!({"kind": "settled"}), Some(done))).await?;
                wait.await?;
                break;
            }
            if step == 0 {
                trader.outbox.clear();
                queue(&tx, json!({"kind": "finish"}))?;
                held = None;
                continue;
            }
            ensure!(step == frames as i64 + 1, "market sequence mismatch");
            let begin = ticks();
            feed.binary(&data[24..])?;
            let event_time = i64::from_le_bytes(data[32..40].try_into()?)
                .checked_mul(1000).context("time overflow")?;
            let mut touched = std::mem::take(feed.simulation_decisions.as_mut().unwrap());
            for &i in &touched {
                trader.time[i] = trader.time[i].max(event_time);
                trader.decide(i, &mut feed);
                let r = &feed.runtimes[i];
                let reason = if r.ready(&feed.ledger) { 0 }
                    else if !r.book.synchronized { 1 }
                    else if r.memory.faulted { 3 } else { 2 };
                readiness[i][reason] += 1;
            }
            touched.clear();
            *feed.simulation_decisions.as_mut().unwrap() = touched;
            frames += 1;
            last_market = ticks();
            if measure && frames > m.warmup { processing_starts.push(begin); processing.push(last_market - begin); }
            if frames == m.warmup {
                work_start=trader.work();
                schedule_start=Some(crate::metrics::scheduling::capture());
                measured_start = ticks();
                cpu_start = cpu();
                if measure { crate::metrics::track_allocations(); }
                allocated_start = crate::metrics::allocated();
            }
            if m.mode == "deterministic" || !trader.outbox.is_empty() {
                let p = commands(&mut trader, frames as i64);
                queue(&tx, p)?;
            }
            held = None;
        }
        ensure!(frames == m.frames, "incomplete frame count");
        let cpu_ns = cpu_end - cpu_start;
        let drain_cpu = cpu() - cpu_end;
        let memory = rss()?;
        let drain = ticks() - measured_end;
        let wall_seconds = started.elapsed().as_secs_f64();
        let buffers_grew=processing.capacity()!=frame_capacity || processing_starts.capacity()!=frame_capacity ||
            applications.capacity()!=event_capacity || delivery.capacity()!=event_capacity || application_starts.capacity()!=event_capacity ||
            delivery_starts.capacity()!=event_capacity || trader.response_times.capacity()!=event_capacity || trader.response_starts.capacity()!=event_capacity;
        let work=|v:[i64;8]|json!({"commands":v[0],"reports":v[1],"accepted":v[2],"fills":v[3],"rejected":v[4],"cancels":v[5],"decisions":v[6],"ready_decisions":v[7]});
        let subtract=|a:[i64;8],b:[i64;8]|std::array::from_fn(|i|a[i]-b[i]);
        if measure {
            use std::io::Write;
            let mut file = std::io::BufWriter::new(std::fs::File::create(format!("{output}.samples.csv"))?);
            writeln!(file, "metric,index,nanoseconds,start_monotonic_ns,end_monotonic_ns")?;
            for (name, samples, starts) in [
                ("frame_processing", &processing, &processing_starts), ("report_application", &applications, &application_starts),
                ("command_creation_to_response_apply", &trader.response_times, &trader.response_starts),
                ("report_delivery_and_apply", &delivery, &delivery_starts),
            ] {
                for (i, s) in samples.iter().enumerate() { writeln!(file, "{name},{i},{s},{},{}",starts[i],starts[i]+s)?; }
            }
        }
        Ok(json!({
            "schema_version": 2, "instrumented": measure, "language": "Rust", "mode": m.mode,
            "completed": true, "frames": frames, "commands": trader.next, "reports": trader.sequence,
            "decisions": trader.decisions, "ready_decisions": trader.ready,
            "trace_hash": format!("{:x}",trader.trace.clone().finalize()), "state": state(&feed),
            "cpu_nanoseconds": cpu_ns, "resident_bytes": memory,
            "measured_work":work(subtract(work_end,work_start)),"warmup_work":work(work_start),
            "drain_work":work(subtract(trader.work(),work_end)),"total_work":work(trader.work()),
            "work_scope":"client commands created and unique reports applied after warmup through end marker; drain excluded",
            "scheduling":crate::metrics::scheduling::report(schedule_start.as_ref().context("no measurement start")?,schedule_end.as_ref().context("no measurement end")?),
            "runtime":{"executor":"tokio current_thread","processor_count":std::thread::available_parallelism().ok().map(|n|n.get()),"tcp_nodelay":true},
            "sample_buffers":{"frame_capacity":frame_capacity,"event_capacity":event_capacity,"growth_detected":buffers_grew},
            "memory_snapshot_phase": "after_drain_before_report",
            "allocated_bytes": if measure { Some(allocated_end-allocated_start) } else { None },
            "drain_cpu_nanoseconds": drain_cpu, "measured_duration_ns": measured_end-measured_start,
            "drain_duration_ns": drain, "wall_seconds": wall_seconds,
            "processing_ns": summary(processing), "report_application_ns": summary(applications),
            "command_creation_to_response_apply_ns": summary(trader.response_times),
            "report_delivery_and_apply_ns": summary(delivery),
            "queue_high_water": {"market": high[0],"reports": high[1],"outbound": high[2]},
            "readiness": m.instruments.iter().enumerate().map(|(i,s)|json!({
                "symbol": s.symbol,"ready": readiness[i][0],"book_unready": readiness[i][1],
                "warming": readiness[i][2],"signal_fault": readiness[i][3]
            })).collect::<Vec<_>>()
        }))
    }.await;
    reader.abort();
    market_reader.abort();
    writer.abort();
    let report = result?;
    std::fs::write(output, serde_json::to_vec(&report)?)?;
    Ok(())
}
