//! SSH 없이 SOCKS5 프록시만 거치는 길(#184). 드라이버에는 SSH 터널과 같은 [`Tunnel`]로 보인다.

use std::sync::Arc;

use dadb_core::{ProxyConfig, SshFailure, Tunnel, TunnelStream};

use crate::socks;

/// `proxy`를 거치는 길. 연결마다 프록시에 새로 닿으므로 미리 여는 것도, 끊길 것도 없다.
#[must_use]
pub fn through_proxy(proxy: ProxyConfig) -> Arc<dyn Tunnel> {
    Arc::new(ProxyPath(proxy))
}

struct ProxyPath(ProxyConfig);

#[async_trait::async_trait]
impl Tunnel for ProxyPath {
    async fn connect(&self, host: &str, port: u16) -> Result<Box<dyn TunnelStream>, SshFailure> {
        match socks::connect(&self.0, host, port).await {
            Ok(stream) => Ok(Box::new(stream)),
            Err(failure) => Err(SshFailure::Proxy(failure)),
        }
    }

    async fn connect_cancel(
        &self,
        host: &str,
        port: u16,
    ) -> Result<Box<dyn TunnelStream>, SshFailure> {
        self.connect(host, port).await
    }

    fn lost(&self) -> Option<String> {
        None
    }
}
