//! Process-lifetime in-memory credentials provider (SPEC-01 REQ-01.4).
//!
//! Secrets are held strictly in memory until zed-kot exits. macOS Keychain is
//! never queried or modified, and no plaintext credentials file is written to
//! disk.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;

use anyhow::Result;
use credentials_provider::CredentialsProvider;
use gpui::AsyncApp;
use parking_lot::Mutex;

/// Thread-safe, process-scoped in-memory credential store.
#[derive(Default)]
pub struct InMemoryCredentialsProvider {
    entries: Mutex<HashMap<String, (String, Vec<u8>)>>,
}

impl InMemoryCredentialsProvider {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn read_sync(&self, url: &str) -> Option<(String, Vec<u8>)> {
        self.entries.lock().get(url).cloned()
    }

    pub fn write_sync(&self, url: &str, username: &str, password: &[u8]) {
        self.entries
            .lock()
            .insert(url.to_string(), (username.to_string(), password.to_vec()));
    }

    pub fn write_if_not_exists_sync(&self, url: &str, username: &str, password: &[u8]) -> bool {
        let mut entries = self.entries.lock();
        if entries.contains_key(url) {
            return false;
        }
        entries.insert(url.to_string(), (username.to_string(), password.to_vec()));
        true
    }

    pub fn delete_sync(&self, url: &str) {
        self.entries.lock().remove(url);
    }
}

impl CredentialsProvider for InMemoryCredentialsProvider {
    fn read_credentials<'a>(
        &'a self,
        url: &'a str,
        _cx: &'a AsyncApp,
    ) -> Pin<Box<dyn Future<Output = Result<Option<(String, Vec<u8>)>>> + 'a>> {
        let value = self.read_sync(url);
        Box::pin(async move { Ok(value) })
    }

    fn write_credentials<'a>(
        &'a self,
        url: &'a str,
        username: &'a str,
        password: &'a [u8],
        _cx: &'a AsyncApp,
    ) -> Pin<Box<dyn Future<Output = Result<()>> + 'a>> {
        self.write_sync(url, username, password);
        Box::pin(async move { Ok(()) })
    }

    fn write_credentials_if_not_exists<'a>(
        &'a self,
        url: &'a str,
        username: &'a str,
        password: &'a [u8],
        _cx: &'a AsyncApp,
    ) -> Pin<Box<dyn Future<Output = Result<bool>> + 'a>> {
        let inserted = self.write_if_not_exists_sync(url, username, password);
        Box::pin(async move { Ok(inserted) })
    }

    fn delete_credentials<'a>(
        &'a self,
        url: &'a str,
        _cx: &'a AsyncApp,
    ) -> Pin<Box<dyn Future<Output = Result<()>> + 'a>> {
        self.delete_sync(url);
        Box::pin(async move { Ok(()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_updates_and_deletes_in_memory_only() {
        let store = InMemoryCredentialsProvider::new();
        assert_eq!(store.read_sync("https://example.test"), None);

        store.write_sync("https://example.test", "alice", b"secret-1");
        assert_eq!(
            store.read_sync("https://example.test"),
            Some(("alice".to_string(), b"secret-1".to_vec()))
        );

        assert!(!store.write_if_not_exists_sync(
            "https://example.test",
            "bob",
            b"secret-2"
        ));
        assert_eq!(
            store.read_sync("https://example.test"),
            Some(("alice".to_string(), b"secret-1".to_vec()))
        );

        assert!(store.write_if_not_exists_sync(
            "https://other.test",
            "bob",
            b"secret-2"
        ));
        assert_eq!(
            store.read_sync("https://other.test"),
            Some(("bob".to_string(), b"secret-2".to_vec()))
        );

        store.delete_sync("https://example.test");
        assert_eq!(store.read_sync("https://example.test"), None);
    }
}
