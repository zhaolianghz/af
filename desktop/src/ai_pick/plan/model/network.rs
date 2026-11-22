use anyhow::{Result, anyhow, bail, ensure};
use futures_util::StreamExt;
use reqwest::{Client, redirect::Policy};
use serde_json::Value;
use std::time::Duration;
use tokio::runtime::Builder;
use url::Url;

pub(super) fn request(
    url: Url,
    key: Option<&str>,
    body: Value,
    check: &dyn Fn() -> Result<()>,
) -> Result<Vec<u8>> {
    check()?;
    let runtime = Builder::new_current_thread().enable_all().build()?;
    let result = runtime.block_on(async {
        let response = read(url, key, body);
        tokio::pin!(response);
        loop {
            tokio::select! {
                value = &mut response => return value,
                _ = tokio::time::sleep(Duration::from_millis(200)) => check()?,
            }
        }
    });
    runtime.shutdown_background();
    result
}

async fn read(url: Url, key: Option<&str>, body: Value) -> Result<Vec<u8>> {
    let mut builder = Client::builder()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(120));
    if crate::ai_pick::loopback(&url) {
        builder = builder.no_proxy();
    }
    let client = builder.build().map_err(|_| anyhow!("模型连接初始化失败"))?;
    let mut request = client
        .post(url)
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .body(serde_json::to_vec(&body)?);
    if let Some(key) = key {
        request = request.bearer_auth(key);
    }
    let response = request
        .send()
        .await
        .map_err(|_| anyhow!("无法连接模型服务或请求超时，请核对 API 地址、网络和服务状态。"))?;
    if !response.status().is_success() {
        return Err(super::status_error(response.status().as_u16()));
    }
    let limit = super::MAX_RESPONSE_BYTES as usize;
    ensure!(
        response.content_length().is_none_or(|n| n <= limit as u64),
        "模型响应过长，请简化条件或更换模型。"
    );
    let mut chunks = response.bytes_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk.map_err(|_| anyhow!("模型响应中断或读取超时，请重试。"))?;
        if bytes.len() + chunk.len() > limit {
            bail!("模型响应过长，请简化条件或更换模型。");
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::Read,
        net::TcpListener,
        sync::atomic::{AtomicBool, Ordering},
        thread,
    };

    #[test]
    fn cancelling_a_delayed_model_releases_the_http_connection() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!(
            "http://{}/v1/chat/completions",
            listener.local_addr().unwrap()
        ))
        .unwrap();
        let received = AtomicBool::new(false);
        thread::scope(|scope| {
            let seen = &received;
            let server = scope.spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut buf = [0_u8; 2048];
                assert!(socket.read(&mut buf).unwrap() > 0);
                seen.store(true, Ordering::Release);
                loop {
                    match socket.read(&mut buf) {
                        Ok(0) => return,
                        Ok(_) => {}
                        Err(err) if err.kind() == std::io::ErrorKind::ConnectionReset => return,
                        Err(err) => panic!("connection was not dropped: {err}"),
                    }
                }
            });
            let check = || {
                ensure!(!received.load(Ordering::Acquire), "cancelled");
                Ok(())
            };
            let error =
                request(url, None, serde_json::json!({"model":"loopback"}), &check).unwrap_err();
            assert!(error.to_string().contains("cancelled"));
            server.join().unwrap();
        });
    }
}
