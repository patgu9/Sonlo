#![allow(dead_code)]

use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

pub async fn spawn_mock_ws_server<F, Fut>(handler: F) -> String
where
    F: FnOnce(tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>, Option<String>) -> Fut
        + Send
        + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock ws");
    let addr = listener.local_addr().expect("mock ws local addr");
    let url = format!("ws://{addr}/ws");

    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.expect("accept tcp");
        let mut captured_api_key: Option<String> = None;
        let ws = tokio_tungstenite::accept_hdr_async(stream, |req: &Request, resp: Response| {
            captured_api_key = req
                .headers()
                .get("x-goog-api-key")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            Ok(resp)
        })
        .await
        .expect("accept ws");
        handler(ws, captured_api_key).await;
    });

    url
}
