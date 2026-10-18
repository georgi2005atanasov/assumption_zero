use super::{AccountEvent, account::drain, bootstrap::Bootstrap};
use crate::{
    domain::Config,
    feed::Feed,
    runtime::{Ledger, Runtime},
};
use ed25519_dalek::SigningKey;
use rust_decimal::Decimal;
use serde_json::json;
use std::sync::atomic::AtomicBool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
#[tokio::test]
async fn bootstrap_uses_local_protocol_fixtures_for_filters_account_orders_and_book() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let responses = [
            json!({"symbols":[{"symbol":"BTCUSDT","status":"TRADING","baseAsset":"BTC","quoteAsset":"USDT","filters":[
                {"filterType":"PRICE_FILTER","tickSize":"0.01","minPrice":"0.01","maxPrice":"0"},
                {"filterType":"LOT_SIZE","stepSize":"0.001","minQty":"0.001","maxQty":"100000"},
                {"filterType":"MIN_NOTIONAL","minNotional":"1"}]}]}),
            json!({"commissionRates":{"maker":"0.001"},"balances":[{"asset":"BTC","free":"100","locked":"0"},{"asset":"USDT","free":"1000000","locked":"0"}]}),
            json!([{"symbol":"BTCUSDT","side":"BUY","status":"PARTIALLY_FILLED","orderId":42,"price":"100","origQty":"1","executedQty":"0.25"}]),
            json!({"lastUpdateId":123,"bids":[["100","10"]],"asks":[["101","20"]]}),
        ];
        for (n, response) in responses.iter().enumerate() {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            loop {
                let mut bytes = [0; 1024];
                let count = socket.read(&mut bytes).await.unwrap();
                assert!(count > 0);
                request.extend_from_slice(&bytes[..count]);
                if request.windows(4).any(|b| b == b"\r\n\r\n") {
                    break;
                }
            }
            let request = String::from_utf8(request).unwrap();
            if n == 1 || n == 2 {
                assert!(request.contains("timestamp="));
                assert!(request.contains("signature="));
                assert!(request.to_lowercase().contains("x-mbx-apikey: test"));
            }
            let body = response.to_string();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        }
    });
    let boot = Bootstrap {
        key: "test".into(),
        signer: SigningKey::from_bytes(&[7; 32]),
        http: reqwest::Client::new(),
        base,
    };
    let instruments = boot.instruments().await.unwrap();
    assert_eq!(instruments[0].tick, Decimal::new(1, 2));
    assert_eq!(instruments[0].max_price, Decimal::MAX);
    let ledger = Ledger::new(vec!["BTC".into(), "USDT".into()]);
    let r = Runtime::new(
        instruments[0].clone(),
        Config {
            book_levels: 1,
            ..Config::default()
        },
        &ledger,
        0,
        10000,
        0,
        false,
    );
    let mut feed = Feed::new(ledger, vec![r], false, false);
    boot.account(&mut feed, true).await.unwrap();
    assert!(feed.ledger.ready);
    assert_eq!(feed.runtimes[0].inventory.target, 100000);
    assert_eq!(feed.runtimes[0].orders[0].filled, 250);
    assert_eq!(feed.runtimes[0].inventory.reserved_buy, 750);
    boot.books(&mut feed).await.unwrap();
    assert!(feed.runtimes[0].book.synchronized);
    assert_eq!(feed.runtimes[0].book.last_id, 123);
    server.await.unwrap();
}

#[tokio::test]
async fn account_queue_overflow_fault_invalidates_market_state() {
    let (ledger, runtimes) = crate::state::synthetic();
    let mut feed = Feed::new(ledger, runtimes, false, false);
    let (tx, mut rx) = mpsc::channel(2);
    for _ in 0..2 {
        tx.try_send(AccountEvent::Balance {
            asset: 0,
            free: Decimal::ONE,
            locked: Decimal::ZERO,
        })
        .unwrap();
    }
    assert!(
        tx.try_send(AccountEvent::Balance {
            asset: 0,
            free: Decimal::ONE,
            locked: Decimal::ZERO
        })
        .is_err()
    );
    assert!(drain(&mut feed, &mut rx, &AtomicBool::new(true)).is_err());
    assert!(!feed.ledger.ready);
}
