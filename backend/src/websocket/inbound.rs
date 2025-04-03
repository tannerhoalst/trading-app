use tokio::net::TcpListener;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::protocol::Message;
use futures_util::{StreamExt, SinkExt};

pub async fn start() {
    let listener = TcpListener::bind("127.0.0.1:8080")
        .await
        .expect("Failed to bind WebSocket listener");

    println!("🔌 WebSocket server listening on ws://127.0.0.1:8080");

    while let Ok((stream, _)) = listener.accept().await {
        tokio::spawn(async move {
            let ws_stream = match accept_async(stream).await {
                Ok(ws) => ws,
                Err(e) => {
                    eprintln!("❌ WebSocket handshake failed: {}", e);
                    return;
                }
            };

            println!("✅ New WebSocket connection");

            let (mut write, mut read) = ws_stream.split();

            while let Some(msg_result) = read.next().await {
                match msg_result {
                    Ok(Message::Text(text)) => {
                        println!("📩 Received: {}", text);
                        let reply = format!("Echo: {}", text);
                        if let Err(e) = write.send(Message::Text(reply.into())).await {
                            eprintln!("❌ Failed to send message: {}", e);
                        }
                    }
                    Ok(Message::Close(_)) => {
                        println!("👋 Client disconnected");
                        break;
                    }
                    Ok(_) => {}
                    Err(e) => {
                        eprintln!("⚠️ WebSocket error: {}", e);
                        break;
                    }
                }
            }
        });
    }
}
