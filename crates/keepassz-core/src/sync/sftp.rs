use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::time::Duration;

use secrecy::{ExposeSecret, SecretString};
use ssh2::{RenameFlags, Session};

use crate::sync::{RemoteMeta, SyncBackend, SyncError, SyncResultVal};

/// SFTP sync backend supporting password and SSH private key authentication.
pub struct SftpBackend {
    host: String,
    port: u16,
    username: String,
    remote_path: String,
    password: SecretString,
    private_key_path: String,
    passphrase: SecretString,
}

impl SftpBackend {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        host: &str,
        port: u16,
        username: &str,
        remote_path: &str,
        password: &str,
        private_key_path: &str,
        passphrase: &str,
    ) -> SyncResultVal<Self> {
        let host = host.trim();
        let username = username.trim();
        let remote_path = remote_path.trim();
        if host.is_empty() || username.is_empty() || remote_path.is_empty() {
            return Err(SyncError::InvalidConfig(
                "SFTP host, username, and remote path are required".into(),
            ));
        }
        Ok(Self {
            host: host.to_string(),
            port: if port == 0 { 22 } else { port },
            username: username.to_string(),
            remote_path: remote_path.to_string(),
            password: SecretString::from(password.to_string()),
            private_key_path: private_key_path.trim().to_string(),
            passphrase: SecretString::from(passphrase.to_string()),
        })
    }

    fn connect(&self) -> SyncResultVal<Session> {
        let addr = format!("{}:{}", self.host, self.port)
            .to_socket_addrs()
            .map_err(|e| SyncError::Network(format!("DNS/address error: {e}")))?
            .next()
            .ok_or_else(|| SyncError::Network("Unable to resolve SFTP host".into()))?;
        let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(15))
            .map_err(|e| SyncError::Network(format!("TCP connect failed: {e}")))?;
        let mut sess = Session::new().map_err(|e| SyncError::Protocol(e.to_string()))?;
        sess.set_tcp_stream(tcp);
        sess.set_timeout(20_000);
        sess.handshake()
            .map_err(|e| SyncError::Protocol(format!("SSH handshake failed: {e}")))?;

        if !self.private_key_path.is_empty() {
            let pass = self.passphrase.expose_secret();
            let pass_opt = if pass.is_empty() { None } else { Some(pass) };
            sess.userauth_pubkey_file(
                &self.username,
                None,
                Path::new(&self.private_key_path),
                pass_opt,
            )
            .map_err(|e| SyncError::AuthFailed(format!("SSH key auth failed: {e}")))?;
        } else if !self.password.expose_secret().is_empty() {
            sess.userauth_password(&self.username, self.password.expose_secret())
                .map_err(|e| SyncError::AuthFailed(format!("SSH password auth failed: {e}")))?;
        } else {
            sess.userauth_agent(&self.username)
                .map_err(|e| SyncError::AuthFailed(format!("SSH agent auth failed: {e}")))?;
        }

        if !sess.authenticated() {
            return Err(SyncError::AuthFailed("SFTP authentication failed".into()));
        }
        Ok(sess)
    }
}

impl SyncBackend for SftpBackend {
    fn kind_label(&self) -> &'static str {
        "SFTP"
    }

    fn stat(&self) -> SyncResultVal<Option<RemoteMeta>> {
        let sess = self.connect()?;
        let sftp = sess
            .sftp()
            .map_err(|e| SyncError::Protocol(format!("SFTP init failed: {e}")))?;
        match sftp.stat(Path::new(&self.remote_path)) {
            Ok(stat) => {
                let mtime = stat.mtime.unwrap_or(0);
                let size = stat.size.unwrap_or(0);
                Ok(Some(RemoteMeta {
                    revision: format!("{mtime}:{size}"),
                    size: stat.size,
                    modified: stat.mtime.map(|m| m.to_string()),
                }))
            }
            Err(_) => Ok(None),
        }
    }

    fn download(&self) -> SyncResultVal<Vec<u8>> {
        let sess = self.connect()?;
        let sftp = sess
            .sftp()
            .map_err(|e| SyncError::Protocol(format!("SFTP init failed: {e}")))?;
        let mut file = sftp
            .open(Path::new(&self.remote_path))
            .map_err(|e| SyncError::Protocol(format!("SFTP open failed: {e}")))?;
        let mut buf = Vec::new();
        file.read_to_end(&mut buf)?;
        Ok(buf)
    }

    fn upload(&self, bytes: &[u8], expected_rev: Option<&str>) -> SyncResultVal<RemoteMeta> {
        let sess = self.connect()?;
        let sftp = sess
            .sftp()
            .map_err(|e| SyncError::Protocol(format!("SFTP init failed: {e}")))?;
        let target = Path::new(&self.remote_path);

        if let Some(expected) = expected_rev
            && let Ok(stat) = sftp.stat(target)
        {
            let rev = format!("{}:{}", stat.mtime.unwrap_or(0), stat.size.unwrap_or(0));
            if rev != expected {
                return Err(SyncError::Conflict);
            }
        }

        let tmp_str = format!("{}.kpz.tmp", self.remote_path);
        let tmp_path = Path::new(&tmp_str);
        {
            let mut file = sftp
                .create(tmp_path)
                .map_err(|e| SyncError::Protocol(format!("SFTP create temp failed: {e}")))?;
            file.write_all(bytes)?;
        }

        if sftp
            .rename(
                tmp_path,
                target,
                Some(RenameFlags::OVERWRITE | RenameFlags::ATOMIC),
            )
            .is_err()
        {
            // Fallback for older SFTP servers without atomic overwrite rename.
            let _ = sftp.unlink(target);
            sftp.rename(tmp_path, target, None)
                .map_err(|e| SyncError::Protocol(format!("SFTP rename failed: {e}")))?;
        }

        let stat = sftp
            .stat(target)
            .map_err(|e| SyncError::Protocol(format!("SFTP stat after upload failed: {e}")))?;
        Ok(RemoteMeta {
            revision: format!("{}:{}", stat.mtime.unwrap_or(0), stat.size.unwrap_or(0)),
            size: stat.size,
            modified: stat.mtime.map(|m| m.to_string()),
        })
    }
}
