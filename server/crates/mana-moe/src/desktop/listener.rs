//! Serialize bind and publish on the HTTP accept loop. Neither phone PATCHes
//! nor a failed file replacement may leave the socket and config out of sync.
use crate::App;
use anyhow::{Context, Result, anyhow};
use axum::serve::Listener;
use serde_json::Value;
use std::{io, net::SocketAddr, time::Duration};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot},
};

pub struct Change {
    previous: Value,
    next: Value,
    done: oneshot::Sender<Result<()>>,
}

pub async fn change(app: &App, previous: Value, next: Value) -> Result<()> {
    let (done, rx) = oneshot::channel();
    let tx = app.rebind.get().context("服务尚未启动")?;
    tx.send(Change {
        previous,
        next,
        done,
    })
    .await
    .map_err(|_| anyhow!("服务已停止"))?;
    rx.await.context("服务已停止")?
}

pub struct Managed {
    app: App,
    addr: SocketAddr,
    socket: Option<TcpListener>,
    requests: mpsc::Receiver<Change>,
}

impl axum::extract::connect_info::Connected<axum::serve::IncomingStream<'_, Managed>>
    for crate::http::Peer
{
    fn connect_info(stream: axum::serve::IncomingStream<'_, Managed>) -> Self {
        Self::new(*stream.remote_addr(), stream.io())
    }
}

pub fn listen(app: App, socket: TcpListener) -> Result<Managed> {
    let (tx, requests) = mpsc::channel(1);
    app.rebind.set(tx).map_err(|_| anyhow!("服务已启动"))?;
    Ok(Managed {
        app,
        addr: socket.local_addr()?,
        socket: Some(socket),
        requests,
    })
}

impl Managed {
    async fn replace(&mut self, previous: Value, next: Value) -> Result<()> {
        let host = next["server"]["host"].as_str().unwrap_or("0.0.0.0");
        let port = crate::port(&next)?;
        // Changing the scope on the same port requires releasing the old
        // wildcard/loopback socket first. On a new port keep it until commit.
        if port == self.addr.port() {
            self.socket = None;
        }
        let socket = TcpListener::bind((host, port))
            .await
            .map_err(|e| anyhow!("server.port: 无法监听 {host}:{port}（{e}）"))?;
        let addr = socket.local_addr()?;
        self.app.commit(&previous, next)?;
        self.socket = Some(socket);
        self.addr = addr;
        Ok(())
    }
}

impl Listener for Managed {
    type Io = TcpStream;
    type Addr = SocketAddr;

    fn local_addr(&self) -> io::Result<SocketAddr> {
        Ok(self.addr)
    }

    async fn accept(&mut self) -> (TcpStream, SocketAddr) {
        loop {
            if self.socket.is_none() {
                self.socket = TcpListener::bind(self.addr).await.ok();
            }
            tokio::select! {
                conn = async {
                    if let Some(socket) = self.socket.as_mut() {
                        return Some(Listener::accept(socket).await);
                    }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    None
                } => if let Some(pair) = conn { return pair; },
                Some(request) = self.requests.recv() => {
                    let mut outcome = self.replace(request.previous,request.next).await;
                    if self.socket.is_none() {
                        self.socket = TcpListener::bind(self.addr).await.ok();
                        if self.socket.is_none() {
                            outcome = Err(anyhow!("server.port: 切换失败，正在重试恢复原监听地址"));
                        }
                    }
                    let _ = request.done.send(outcome);
                }
            }
        }
    }
}
