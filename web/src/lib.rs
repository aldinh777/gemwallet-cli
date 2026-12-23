use axum::extract::ws::{Message, WebSocket};
use serde::Deserialize;
use std::{io, time::Duration};
use tokio::{
    sync::mpsc,
    time::{interval, timeout},
};

pub struct Session(WebSocket);

pub trait Application {
    type BackgroundEvent;

    fn should_quit(&self) -> bool;
    fn view(&self) -> serde_json::Value;
    fn act(&mut self, action: &Action);
    fn handle_background(&mut self, event: Self::BackgroundEvent);
    fn on_tick(&mut self);
}

mod server;
mod startup;
pub use server::connect;

#[derive(Deserialize)]
pub struct Action {
    revision: u64,
    pub name: String,
    #[serde(default)]
    pub index: usize,
    #[serde(default)]
    fields: std::collections::HashMap<String, String>,
}

impl Action {
    pub fn field(&self, name: &str) -> &str {
        self.fields
            .get(name)
            .map(String::as_str)
            .unwrap_or_default()
    }
}

impl Drop for Action {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        for value in self.fields.values_mut() {
            value.zeroize();
        }
    }
}

impl Session {
    pub async fn run<A: Application>(
        self,
        mut app: A,
        mut events: mpsc::UnboundedReceiver<A::BackgroundEvent>,
    ) -> io::Result<()> {
        let Self(mut socket) = self;
        let mut revision = 0u64;
        let mut reply = None;
        let mut tick = interval(Duration::from_millis(250));
        let mut heartbeat = interval(Duration::from_secs(10));
        let mut last_response = tokio::time::Instant::now();
        let mut last_input = last_response;
        let mut previous = zeroize::Zeroizing::new(String::new());
        while !app.should_quit() {
            let output = zeroize::Zeroizing::new(serde_json::to_string(&app.view())?);
            if reply.is_some() || previous != output {
                revision += 1;
                let accepted = serde_json::to_string(&reply.take())?;
                let frame = format!(
                    r#"{{"revision":{revision},"accepted":{accepted},"view":{}}}"#,
                    output.as_str()
                );
                timeout(
                    Duration::from_secs(5),
                    socket.send(Message::Text(frame.into())),
                )
                .await?
                .map_err(io::Error::other)?;
                previous = output;
            }
            tokio::select! {
                message = socket.recv() => {
                    let Some(message) = message else { break };
                    let text = match message.map_err(io::Error::other)? {
                        Message::Text(text) => text,
                        Message::Pong(_) => {
                            last_response = tokio::time::Instant::now();
                            continue;
                        },
                        Message::Ping(_) => continue,
                        _ => break,
                    };
                    let Ok(input) = serde_json::from_str::<Action>(&text) else { break };
                    last_input = tokio::time::Instant::now();
                    if input.revision == revision {
                        app.act(&input);
                    }
                    reply = Some(input.revision == revision);
                }
                Some(event) = events.recv() => app.handle_background(event),
                _ = tick.tick() => app.on_tick(),
                _ = heartbeat.tick() => {
                    if last_response.elapsed() > Duration::from_secs(30) || last_input.elapsed() > Duration::from_secs(300) { break; }
                    timeout(Duration::from_secs(5), socket.send(Message::Ping(Default::default()))).await?.map_err(io::Error::other)?;
                }
            }
        }
        Ok(())
    }
}
