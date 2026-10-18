use super::{
    protocol::{Event, Packet},
    trader::Trader,
    transport::{ExchangeChannel, next_application_message},
};
use crate::{
    domain::{Order, Status},
    feed::Feed,
};
use futures_util::{SinkExt, StreamExt};
use rust_decimal::Decimal;
use tokio_tungstenite::{connect_async, tungstenite::Message};
#[tokio::test]
async fn keepalives_are_filtered_but_data_and_close_frames_are_not() {
    for channel in [ExchangeChannel::Orders, ExchangeChannel::Market] {
        let payload = match channel {
            ExchangeChannel::Orders => Message::Text("{\"kind\":\"reports\"}".into()),
            ExchangeChannel::Market => Message::Binary(vec![1, 2, 3].into()),
        };
        let expected = payload.clone().into_data().to_vec();
        let mut stream = futures_util::stream::iter([
            Ok(Message::Pong(vec![].into())),
            Ok(Message::Ping(vec![7].into())),
            Ok(Message::Pong(vec![7].into())),
            Ok(payload),
            Ok(Message::Close(None)),
        ]);
        assert_eq!(
            next_application_message(&mut stream, channel)
                .await
                .unwrap(),
            expected
        );
        let error = next_application_message(&mut stream, channel)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("closed before session completion"));
    }
    // An empty application message is still invalid JSON, not a keep-alive.
    let mut empty = futures_util::stream::iter([Ok(Message::Text("".into()))]);
    let data = next_application_message(&mut empty, ExchangeChannel::Orders)
        .await
        .unwrap();
    assert!(serde_json::from_slice::<Packet>(&data).is_err());
    let mut wrong = futures_util::stream::iter([Ok(Message::Text("{}".into()))]);
    assert!(
        next_application_message(&mut wrong, ExchangeChannel::Market)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn socket_reader_answers_pings_and_skips_unsolicited_pongs() {
    use tokio::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        for channel in [ExchangeChannel::Orders, ExchangeChannel::Market] {
            socket.send(Message::Ping(vec![9, 8].into())).await.unwrap();
            let reply = tokio::time::timeout(std::time::Duration::from_secs(2), socket.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            assert_eq!(reply, Message::Pong(vec![9, 8].into()));
            socket.send(Message::Pong(vec![].into())).await.unwrap();
            socket
                .send(match channel {
                    ExchangeChannel::Orders => Message::Text("{}".into()),
                    ExchangeChannel::Market => Message::Binary(vec![1, 2, 3].into()),
                })
                .await
                .unwrap();
        }
    });
    let (socket, _) = connect_async(format!("ws://{address}")).await.unwrap();
    // Production readers poll split streams while another task owns the sink.
    let (_sink, mut stream) = socket.split();
    assert_eq!(
        next_application_message(&mut stream, ExchangeChannel::Orders)
            .await
            .unwrap(),
        b"{}".as_slice()
    );
    assert_eq!(
        next_application_message(&mut stream, ExchangeChannel::Market)
            .await
            .unwrap(),
        vec![1, 2, 3]
    );
    server.await.unwrap();
}

#[test]
fn fill_then_late_cancel_rejection_is_safe_and_duplicate_is_idempotent() {
    let (ledger, runtimes) = crate::state::synthetic();
    let mut f = Feed::new(ledger, runtimes, true, false);
    f.runtimes[0].orders[0] = Order {
        id: 42,
        price: 100,
        quantity: 10,
        filled: 0,
        status: Status::New,
        active: true,
    };
    let mut t = Trader::new(f.runtimes.len());
    t.decide(0, &mut f);
    assert_eq!(t.outbox.len(), 1);
    let cancel = t.outbox[0].clone();
    assert_eq!(cancel.action, "cancel");
    t.apply(
        Event {
            sequence: 1,
            command_id: 99,
            intent: 99,
            instrument: 0,
            buy: true,
            order_id: 42,
            kind: "execution".into(),
            status: 4,
            filled: 10,
            price: 100,
            reason: String::new(),
            balances: vec![],
            server_ticks: 0,
        },
        &mut f,
        false,
    )
    .unwrap();
    let reject = Event {
        sequence: 2,
        command_id: cancel.id,
        intent: cancel.intent,
        instrument: 0,
        buy: true,
        order_id: 42,
        kind: "reject".into(),
        status: 6,
        filled: 0,
        price: 100,
        reason: "unknown_or_terminal_order".into(),
        balances: vec![],
        server_ticks: 0,
    };
    t.apply(reject.clone(), &mut f, false).unwrap();
    t.apply(reject.clone(), &mut f, false).unwrap();
    t.settled(&f).unwrap();
    assert_eq!(f.ledger.pending_count(), 0);
    assert!(!f.runtimes[0].orders[0].active);
    let mut corrupt = reject;
    corrupt.price += 1;
    assert!(t.apply(corrupt, &mut f, false).is_err());
}

#[test]
fn buy_risk_includes_fee() {
    let (mut ledger, runtimes) = crate::state::synthetic();
    let i = &runtimes[0].instrument;
    let quote = ledger.asset(&i.quote).unwrap();
    ledger.fee = Decimal::new(1, 3);
    let cost = i.price(100) * i.quantity(10);
    ledger.set_balance(quote, cost, Decimal::ZERO);
    assert!(ledger.reserve(i, true, 100, 10, true).is_none());
    ledger.set_balance(quote, cost * (Decimal::ONE + ledger.fee), Decimal::ZERO);
    assert!(ledger.reserve(i, true, 100, 10, true).is_some());
    assert_eq!(ledger.free(quote), Decimal::ZERO);
}
