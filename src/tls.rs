//! 内置 HTTPS：加载正式 PEM 证书，或生成并持久化本地自签名证书。

use axum_server::tls_rustls::RustlsConfig;
use rcgen::{CertificateParams, DnType, ExtendedKeyUsagePurpose, KeyPair, KeyUsagePurpose};
use std::net::SocketAddr;
use std::path::PathBuf;
use tracing::{info, warn};

#[derive(Debug, Clone)]
pub struct TlsConfig {
    pub cert: PathBuf,
    pub key: PathBuf,
    pub directory: PathBuf,
    pub hostname: String,
}

impl TlsConfig {
    pub fn from_env() -> anyhow::Result<Option<Self>> {
        let enabled = match std::env::var("HTTPS_ENABLED").unwrap_or_else(|_| "true".into()).trim().to_ascii_lowercase().as_str() {
            "" | "1" | "true" | "yes" | "on" => true,
            "0" | "false" | "no" | "off" => return Ok(None),
            other => anyhow::bail!("HTTPS_ENABLED 值无效: {other}（请使用 true 或 false）"),
        };
        if !enabled {
            return Ok(None);
        }
        let directory = PathBuf::from(std::env::var("TLS_DIR").unwrap_or_else(|_| "data/tls".into()));
        let cert = std::env::var("TLS_CERT").map(PathBuf::from).unwrap_or_else(|_| directory.join("cert.pem"));
        let key = std::env::var("TLS_KEY").map(PathBuf::from).unwrap_or_else(|_| directory.join("key.pem"));
        let hostname = std::env::var("TLS_HOST").unwrap_or_else(|_| "localhost".into());
        if hostname.trim().is_empty() || hostname.contains(['/', '\\', '\0']) {
            anyhow::bail!("TLS_HOST 必须是非空主机名，不能包含路径分隔符");
        }
        Ok(Some(Self { cert, key, directory, hostname }))
    }

    /// 返回 true 表示使用自签名证书（浏览器/阅读器需要手动信任）。
    pub async fn load_or_create(&self) -> anyhow::Result<(RustlsConfig, bool)> {
        match (self.cert.exists(), self.key.exists()) {
            (true, true) => {
                let config = RustlsConfig::from_pem_file(&self.cert, &self.key).await?;
                info!("HTTPS 已启用，使用证书: {:?}", self.cert);
                Ok((config, false))
            }
            (false, false) => {
                if std::env::var_os("TLS_CERT").is_some() || std::env::var_os("TLS_KEY").is_some() {
                    anyhow::bail!("TLS_CERT 和 TLS_KEY 必须同时提供；自定义证书不会自动生成");
                }
                let (cert_pem, key_pem) = self.generate_self_signed()?;
                self.persist(&cert_pem, &key_pem)?;
                let config = RustlsConfig::from_pem(self.cert_pem_bytes(&cert_pem)?, self.key_pem_bytes(&key_pem)?).await?;
                warn!("HTTPS 使用自签名证书，浏览器和 OPDS/WebDAV 客户端会提示不受信任；证书目录: {:?}", self.directory);
                info!("可将 {:?} 导入本机“受信任的根证书颁发机构”后访问", self.cert);
                Ok((config, true))
            }
            _ => anyhow::bail!("证书和私钥必须同时存在: {:?} / {:?}", self.cert, self.key),
        }
    }

    fn generate_self_signed(&self) -> anyhow::Result<(String, String)> {
        let mut names = vec!["localhost".to_string(), "127.0.0.1".to_string(), "::1".to_string()];
        if !names.iter().any(|name| name.eq_ignore_ascii_case(&self.hostname)) {
            names.push(self.hostname.clone());
        }
        let mut params = CertificateParams::new(names)?;
        params.distinguished_name.push(DnType::CommonName, &self.hostname);
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature, KeyUsagePurpose::KeyEncipherment];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        let now = time::OffsetDateTime::now_utc();
        params.not_before = now - time::Duration::days(1);
        params.not_after = now + time::Duration::days(3650);
        let key = KeyPair::generate()?;
        let cert = params.self_signed(&key)?;
        Ok((cert.pem(), key.serialize_pem()))
    }

    fn persist(&self, cert: &str, key: &str) -> anyhow::Result<()> {
        std::fs::create_dir_all(&self.directory)?;
        // 仅当两者都不存在时创建；不覆盖用户已有的证书或私钥。
        let cert_tmp = self.cert.with_extension("pem.tmp");
        let key_tmp = self.key.with_extension("pem.tmp");
        std::fs::write(&cert_tmp, cert)?;
        std::fs::write(&key_tmp, key)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&key_tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(&cert_tmp, &self.cert)?;
        std::fs::rename(&key_tmp, &self.key)?;
        Ok(())
    }

    fn cert_pem_bytes(&self, pem: &str) -> anyhow::Result<Vec<u8>> {
        // 内存证书与磁盘证书一致；读取失败时直接报错，不静默降级。
        let disk = std::fs::read(&self.cert)?;
        if disk != pem.as_bytes() {
            anyhow::bail!("证书文件写入校验失败: {:?}", self.cert);
        }
        Ok(disk)
    }

    fn key_pem_bytes(&self, pem: &str) -> anyhow::Result<Vec<u8>> {
        let disk = std::fs::read(&self.key)?;
        if disk != pem.as_bytes() {
            anyhow::bail!("私钥文件写入校验失败: {:?}", self.key);
        }
        Ok(disk)
    }
}

pub async fn serve(
    app: axum::Router,
    addr: SocketAddr,
    config: &TlsConfig,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    let (tls, _self_signed) = config.load_or_create().await?;
    let handle = axum_server::Handle::new();
    let shutdown_handle = handle.clone();
    tokio::spawn(async move {
        shutdown.await;
        shutdown_handle.shutdown();
    });
    info!("服务已启动: https://{}", addr);
    axum_server::bind_rustls(addr, tls)
        .handle(handle)
        .serve(app.into_make_service())
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ip_and_hostname_sans() {
        assert!("192.168.1.8".parse::<std::net::IpAddr>().is_ok());
        assert!("lib.example.com".parse::<std::net::IpAddr>().is_err());
    }

    #[tokio::test]
    async fn missing_half_of_custom_pair_is_rejected() {
        let dir = std::env::temp_dir().join(format!("edu-tls-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let cert = dir.join("cert.pem");
        std::fs::write(&cert, "test").unwrap();
        let config = TlsConfig { cert, key: dir.join("key.pem"), directory: dir.clone(), hostname: "localhost".into() };
        assert!(config.load_or_create().await.is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
