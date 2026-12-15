//! Opt-in, single-project HTTPS listener. Local launcher credentials never work here.
use crate::{digest, router, uid, App};
use anyhow::{ensure, Context, Result};
use axum::{
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    net::Ipv4Addr,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    net::TcpListener,
    sync::{Mutex, Semaphore},
    time::timeout,
};
use tokio_rustls::{
    rustls::{pki_types::PrivatePkcs8KeyDer, ServerConfig},
    TlsAcceptor,
};

const TTL: Duration = Duration::from_secs(12 * 3600);
const PAIR_FOR: Duration = Duration::from_secs(300);

#[derive(Clone, Copy)]
struct Network {
    ip: Ipv4Addr,
    mask: u32,
}
impl Network {
    fn parse(input: &str) -> Result<Self> {
        let (ip, bits) = input
            .split_once('/')
            .context("请提供具体私网地址和前缀长度，例如 192.168.1.20/24")?;
        let ip = ip.parse::<Ipv4Addr>()?;
        let bits = bits.parse::<u32>()?;
        ensure!(
            ip.is_private() && (16..=30).contains(&bits),
            "仅允许私网 IPv4，前缀长度为 16 至 30"
        );
        let net = Self {
            ip,
            mask: u32::MAX << (32 - bits),
        };
        ensure!(net.admits(ip), "请使用网卡地址，不能使用网络号或广播地址");
        Ok(net)
    }
    fn admits(self, ip: Ipv4Addr) -> bool {
        let host = u32::from(ip) & !self.mask;
        host != 0 && host != !self.mask && (u32::from(ip) ^ u32::from(self.ip)) & self.mask == 0
    }
}

struct Code {
    digits: String,
    created: Instant,
    attempts: u8,
}
#[derive(Default)]
struct Access {
    code: Option<Code>,
    // Store only session digests. Discard all access on process exit.
    sessions: HashMap<String, Instant>,
}
impl Access {
    fn clean(&mut self) {
        self.sessions.retain(|_, issued| issued.elapsed() < TTL);
        if self
            .code
            .as_ref()
            .is_some_and(|c| c.created.elapsed() >= PAIR_FOR || c.attempts >= 5)
        {
            self.code = None;
        }
    }
    fn exchange(&mut self, guess: &str) -> Option<String> {
        self.clean();
        let code = self.code.as_mut()?;
        code.attempts += 1;
        if guess != code.digits {
            return None;
        }
        self.code = None;
        let token = uid();
        if self.sessions.len() >= 8 {
            let oldest = self
                .sessions
                .iter()
                .min_by_key(|(_, t)| **t)
                .unwrap()
                .0
                .clone();
            self.sessions.remove(&oldest);
        }
        self.sessions.insert(digest(&token), Instant::now());
        Some(token)
    }
}

pub struct Share {
    host: String,
    fingerprint: String,
    cookie: String,
    access: Mutex<Access>,
}
impl Share {
    // Only callable through the authenticated localhost handler.
    pub async fn manage(&self, op: &str) -> Value {
        let mut state = self.access.lock().await;
        state.clean();
        match op {
            "lan.issue" => {
                let digits = format!("{:08}", uuid::Uuid::new_v4().as_u128() % 100_000_000);
                state.code = Some(Code {
                    digits,
                    created: Instant::now(),
                    attempts: 0,
                });
            }
            "lan.revoke" => *state = Access::default(),
            _ => {}
        }
        json!({"url":format!("https://{}/",self.host),"fingerprint":self.fingerprint,
            "code":state.code.as_ref().map(|c|&c.digits),
            "seconds":state.code.as_ref().map_or(0, |c|PAIR_FOR.saturating_sub(c.created.elapsed()).as_secs()),
            "devices":state.sessions.len()})
    }
    pub async fn valid(&self, headers: &HeaderMap) -> bool {
        let Some(token) = headers
            .get(header::COOKIE)
            .and_then(|h| h.to_str().ok())
            .and_then(|s| {
                s.split(';')
                    .filter_map(|v| v.trim().split_once('='))
                    .find(|(k, _)| *k == self.cookie)
            })
            .map(|(_, v)| v)
        else {
            return false;
        };
        let mut state = self.access.lock().await;
        state.clean();
        state.sessions.contains_key(&digest(token))
    }
    pub async fn pair(&self, body: &Value) -> Response {
        let mut state = self.access.lock().await;
        let Some(token) = state.exchange(body["code"].as_str().unwrap_or_default()) else {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({"error":"配对码无效、已使用或已过期，请在电脑端重新生成。"})),
            )
                .into_response();
        };
        (
            [(
                header::SET_COOKIE,
                format!(
                    "{}={token}; Secure; HttpOnly; SameSite=Strict; Path=/; Max-Age={}",
                    self.cookie,
                    TTL.as_secs()
                ),
            )],
            Json(json!({"ok":true})),
        )
            .into_response()
    }
}

pub fn allowed(op: &str) -> bool {
    matches!(
        op,
        "snapshot"
            | "document"
            | "note"
            | "visualNote"
            | "selection"
            | "review"
            | "edit"
            | "translate"
            | "wholeTranslate"
            | "wholeControl"
            | "glossary"
            | "chooseTranslation"
            | "syncForward"
            | "syncBackward"
            | "pdfPage"
            | "job"
            | "cancel"
            | "apply"
            | "undo"
            | "reject"
    )
}
pub fn redact(registry: &mut Value) {
    if let Some(agents) = registry["agents"].as_array_mut() {
        agents.retain(|a| a["installed"] == true);
        for agent in agents {
            *agent = json!({"id":agent["id"],"name":agent["name"],"protocol":agent["protocol"],
                "custom":agent["custom"],"installed":true,"demo":agent["demo"],
                "probe":{"status":agent["probe"]["status"]}});
        }
    }
}

pub async fn start(app: &mut App, input: &str, port: u16) -> Result<()> {
    let network = Network::parse(input)?;
    let listener = TcpListener::bind((network.ip, port))
        .await
        .context("无法绑定指定局域网地址")?;
    let address = listener.local_addr()?;
    let host = if address.port() == 443 {
        network.ip.to_string()
    } else {
        address.to_string()
    };
    let rcgen::CertifiedKey { cert, signing_key } =
        rcgen::generate_simple_self_signed(vec![network.ip.to_string()])?;
    let fingerprint = digest(cert.der()).to_uppercase();
    let config = ServerConfig::builder_with_provider(Arc::new(
        tokio_rustls::rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_no_client_auth()
    .with_single_cert(
        vec![cert.der().clone()],
        PrivatePkcs8KeyDer::from(signing_key.serialize_der()).into(),
    )?;
    let tls = TlsAcceptor::from(Arc::new(config));
    let share = Arc::new(Share {
        host: host.clone(),
        fingerprint,
        cookie: format!("__Host-paperpair-{}", address.port()),
        access: Default::default(),
    });
    eprintln!(
        "局域网 https://{host}/  配对码在本机「论文项目」中生成。证书 SHA-256 {}",
        share.fingerprint
    );
    app.share = Some(share);
    let mut remote = app.clone();
    remote.host = host;
    remote.remote = true;
    let service = TowerToHyperService::new(router(remote));
    let limit = Arc::new(Semaphore::new(64));
    tokio::spawn(async move {
        loop {
            let Ok((socket, peer)) = listener.accept().await else {
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            };
            let std::net::IpAddr::V4(ip) = peer.ip() else {
                continue;
            };
            if !network.admits(ip) {
                continue;
            }
            let Ok(permit) = limit.clone().try_acquire_owned() else {
                continue;
            };
            let tls = tls.clone();
            let service = service.clone();
            tokio::spawn(async move {
                let _permit = permit;
                let Ok(Ok(stream)) = timeout(Duration::from_secs(8), tls.accept(socket)).await
                else {
                    return;
                };
                let _ = hyper::server::conn::http1::Builder::new()
                    .timer(TokioTimer::new())
                    .header_read_timeout(Duration::from_secs(15))
                    .serve_connection(TokioIo::new(stream), service)
                    .with_upgrades()
                    .await;
            });
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_interface_only() {
        let n = Network::parse("192.168.3.35/26").unwrap();
        for (end, allowed) in [(0, false), (1, true), (62, true), (63, false), (64, false)] {
            assert_eq!(n.admits(Ipv4Addr::new(192, 168, 3, end)), allowed);
        }
        for invalid in [
            "127.0.0.1/24",
            "0.0.0.0/0",
            "10.1.1.2/8",
            "8.8.8.8/24",
            "192.168.0.255/24",
            "192.168.1.0/24",
        ] {
            assert!(Network::parse(invalid).is_err());
        }
    }

    #[tokio::test]
    async fn one_time_and_revocable() {
        let s = Share {
            host: String::new(),
            fingerprint: String::new(),
            cookie: "test".into(),
            access: Default::default(),
        };
        let code = s.manage("lan.issue").await["code"].clone();
        let mut a = s.access.lock().await;
        for _ in 0..5 {
            assert!(a.exchange("invalid").is_none());
        }
        assert!(a.exchange(code.as_str().unwrap()).is_none());
        drop(a);
        let code = s.manage("lan.issue").await["code"].clone();
        let token = s
            .access
            .lock()
            .await
            .exchange(code.as_str().unwrap())
            .unwrap();
        assert!(s
            .access
            .lock()
            .await
            .exchange(code.as_str().unwrap())
            .is_none());
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, format!("test={token}").parse().unwrap());
        assert!(s.valid(&h).await);
        s.manage("lan.revoke").await;
        assert!(!s.valid(&h).await);
        for op in [
            "openProject",
            "build",
            "agent.save",
            "agent.probe",
            "lan.issue",
            "lan.status",
            "propose",
        ] {
            assert!(!allowed(op));
        }
    }
}
