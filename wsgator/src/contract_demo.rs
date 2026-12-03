//! One fixed WebSocket contract on a private loopback fixture.

use std::{io, net::Ipv4Addr, time::Duration};

use futures::{SinkExt, StreamExt};
use tokio::{
    net::{TcpListener, TcpStream},
    time::{Instant, timeout_at},
};
use tokio_tungstenite::{
    WebSocketStream, accept_async, client_async,
    tungstenite::{Error as WsError, Message},
};

const DEADLINE: Duration = Duration::from_secs(5);
const SUBSCRIBE: &str = "subscribe:status";
const SUBSCRIBED: &str = "subscribed:status";
const EVENT: &str = "event:status:42";
const PING: &[u8] = b"contract-demo";

type Socket = WebSocketStream<TcpStream>;

#[derive(Debug, PartialEq, Eq)]
pub struct ContractReport {
    /// Time from sending Ping to receiving its matching Pong.
    pub ping_rtt: Duration,
    /// Time from sending the subscription to receiving its acknowledgement.
    pub subscription_latency: Duration,
    /// Time from sending the subscription to receiving the expected event.
    pub event_latency: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Setup,
    Handshake,
    Ping,
    Subscription,
    Event,
    Close,
}

impl Step {
    /// A stable, payload-free name for the stage.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Setup => "setup",
            Self::Handshake => "handshake",
            Self::Ping => "ping",
            Self::Subscription => "subscription",
            Self::Event => "event",
            Self::Close => "close",
        }
    }
}

#[derive(Debug)]
pub enum ContractError {
    DeadlineExceeded,
    Io(io::Error),
    WebSocket {
        step: Step,
        category: &'static str,
    },
    UnexpectedPeer,
    UnexpectedMessage {
        step: Step,
        expected: Message,
        actual: Option<Message>,
    },
}

impl ContractError {
    /// The stage that reported the error, if it is specific to one stage.
    pub const fn step(&self) -> Option<Step> {
        match self {
            Self::DeadlineExceeded => None,
            Self::Io(_) | Self::UnexpectedPeer => Some(Step::Setup),
            Self::WebSocket { step, .. } | Self::UnexpectedMessage { step, .. } => Some(*step),
        }
    }

    fn websocket(step: Step, error: WsError) -> Self {
        let category = match error {
            WsError::Io(_) => "I/O",
            WsError::Protocol(_) => "protocol",
            WsError::Capacity(_) => "capacity",
            _ => "connection",
        };
        Self::WebSocket { step, category }
    }
}

impl std::fmt::Display for ContractError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let frame = |value: &Message| match value {
            Message::Text(_) => "text",
            Message::Binary(_) => "binary",
            Message::Ping(_) => "ping",
            Message::Pong(_) => "pong",
            Message::Close(_) => "close",
            Message::Frame(_) => "raw frame",
        };
        if let Some(step) = self.step() {
            write!(out, "{}: ", step.as_str())?;
        }
        match self {
            Self::DeadlineExceeded => {
                out.write_str("local fixture exceeded the five-second deadline")
            }
            Self::Io(error) => write!(out, "local fixture I/O failed ({:?})", error.kind()),
            Self::WebSocket { category, .. } => {
                write!(out, "local WebSocket exchange failed ({category})")
            }
            Self::UnexpectedPeer => out.write_str("an unexpected peer reached the local fixture"),
            Self::UnexpectedMessage {
                expected,
                actual: Some(actual),
                ..
            } if frame(expected) == frame(actual) => {
                write!(out, "unexpected {} payload", frame(actual))
            }
            Self::UnexpectedMessage {
                expected, actual, ..
            } => write!(
                out,
                "expected {}; received {}",
                frame(expected),
                actual.as_ref().map(frame).unwrap_or("end of stream")
            ),
        }
    }
}

impl From<io::Error> for ContractError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Fixed cases supported by the built-in loopback lab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabCase {
    Healthy,
    WrongEventId,
    WrongSubscriptionAck,
}

/// Runs the demo once, including the opening and closing WebSocket handshakes.
pub async fn run_contract_demo() -> Result<ContractReport, ContractError> {
    run_lab_case(LabCase::Healthy).await
}

/// Runs a fixed case once on a fresh private loopback fixture.
pub async fn run_lab_case(case: LabCase) -> Result<ContractReport, ContractError> {
    let deadline = Instant::now() + DEADLINE;
    let result = timeout_at(deadline, exchange(case)).await;
    match result {
        Ok(result) if Instant::now() < deadline => result,
        _ => Err(ContractError::DeadlineExceeded),
    }
}

async fn exchange(case: LabCase) -> Result<ContractReport, ContractError> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let address = listener.local_addr()?;
    let (client, server) = tokio::try_join!(TcpStream::connect(address), listener.accept())?;
    drop(listener);
    let (server, peer) = server;
    // A different local process could otherwise win the race to the listener.
    if peer != client.local_addr()? {
        return Err(ContractError::UnexpectedPeer);
    }

    let request = format!("ws://{address}/contract-demo");
    let ((client, _), server) =
        tokio::try_join!(client_async(request, client), accept_async(server))
            .map_err(|error| ContractError::websocket(Step::Handshake, error))?;
    let (report, served) = tokio::join!(check_contract(client), serve_fixture(server, case));
    served?;
    report
}

async fn serve_fixture(mut socket: Socket, case: LabCase) -> Result<(), ContractError> {
    expect(&mut socket, Step::Ping, Message::Ping(PING.into())).await?;
    socket
        .flush()
        .await
        .map_err(|error| ContractError::websocket(Step::Ping, error))?;
    expect(&mut socket, Step::Subscription, Message::text(SUBSCRIBE)).await?;
    let (ack, event) = match case {
        LabCase::Healthy => (SUBSCRIBED, Some(EVENT)),
        LabCase::WrongEventId => (SUBSCRIBED, Some("event:status:43")),
        LabCase::WrongSubscriptionAck => ("subscribed:other", None),
    };
    send(&mut socket, Step::Subscription, Message::text(ack)).await?;
    if let Some(event) = event {
        send(&mut socket, Step::Event, Message::text(event)).await?;
    }
    expect(&mut socket, Step::Close, Message::Close(None)).await?;
    socket
        .flush()
        .await
        .map_err(|error| ContractError::websocket(Step::Close, error))
}

async fn check_contract(mut socket: Socket) -> Result<ContractReport, ContractError> {
    let report = measure_contract(&mut socket).await;
    let close = async {
        send(&mut socket, Step::Close, Message::Close(None)).await?;
        expect(&mut socket, Step::Close, Message::Close(None)).await
    }
    .await;
    let report = report?;
    close?;
    Ok(report)
}

async fn measure_contract(socket: &mut Socket) -> Result<ContractReport, ContractError> {
    let ping_started = Instant::now();
    send(socket, Step::Ping, Message::Ping(PING.into())).await?;
    expect(socket, Step::Ping, Message::Pong(PING.into())).await?;
    let ping_rtt = ping_started.elapsed();

    let subscription_started = Instant::now();
    send(socket, Step::Subscription, Message::text(SUBSCRIBE)).await?;
    expect(socket, Step::Subscription, Message::text(SUBSCRIBED)).await?;
    let subscription_latency = subscription_started.elapsed();
    expect(socket, Step::Event, Message::text(EVENT)).await?;
    let event_latency = subscription_started.elapsed();

    Ok(ContractReport {
        ping_rtt,
        subscription_latency,
        event_latency,
    })
}

async fn send(socket: &mut Socket, step: Step, message: Message) -> Result<(), ContractError> {
    socket
        .send(message)
        .await
        .map_err(|error| ContractError::websocket(step, error))
}

async fn expect(socket: &mut Socket, step: Step, expected: Message) -> Result<(), ContractError> {
    let actual = socket
        .next()
        .await
        .transpose()
        .map_err(|error| ContractError::websocket(step, error))?;
    if actual.as_ref() == Some(&expected) {
        return Ok(());
    }
    Err(ContractError::UnexpectedMessage {
        step,
        expected,
        actual,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn accepts_the_fixed_contract() {
        let report = run_contract_demo().await.unwrap();
        assert!(report.ping_rtt < DEADLINE);
        assert!(report.subscription_latency <= report.event_latency);
        assert!(report.event_latency < DEADLINE);
    }

    #[tokio::test]
    async fn rejects_an_unexpected_event_id() {
        let error = run_lab_case(LabCase::WrongEventId).await.unwrap_err();
        assert_eq!(error.step(), Some(Step::Event));
        assert_eq!(error.to_string(), "event: unexpected text payload");
        let ContractError::UnexpectedMessage {
            step,
            expected,
            actual,
        } = error
        else {
            panic!("expected an event mismatch, received {error:?}");
        };
        assert_eq!(step, Step::Event);
        assert_eq!(expected, Message::text("event:status:42"));
        assert_eq!(actual, Some(Message::text("event:status:43")));
    }

    #[tokio::test]
    async fn rejects_an_unexpected_subscription_ack() {
        let error = run_lab_case(LabCase::WrongSubscriptionAck)
            .await
            .unwrap_err();
        assert_eq!(error.step(), Some(Step::Subscription));
        assert_eq!(error.to_string(), "subscription: unexpected text payload");
        let ContractError::UnexpectedMessage {
            expected, actual, ..
        } = error
        else {
            panic!("expected a subscription mismatch, received {error:?}");
        };
        assert_eq!(expected, Message::text("subscribed:status"));
        assert_eq!(actual, Some(Message::text("subscribed:other")));
    }
}
