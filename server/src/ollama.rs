use futures_util::{Stream, StreamExt};
use serde::{Deserialize, Serialize};

#[derive(Clone)]
pub struct Ollama {
    base: String,
    http: reqwest::Client,
}

#[derive(Deserialize)]
struct Tags {
    models: Vec<TagModel>,
}

#[derive(Deserialize)]
struct TagModel {
    name: String,
}

#[derive(Serialize, Clone)]
pub struct ChatMsg {
    pub role: String,
    pub content: String,
}

#[derive(Deserialize)]
struct ChatChunk {
    message: Option<ChunkMsg>,
    #[serde(default)]
    done: bool,
}

#[derive(Deserialize)]
struct ChunkMsg {
    content: String,
}

impl Ollama {
    pub fn new(base: String) -> Self {
        Ollama { base: base.trim_end_matches('/').to_string(), http: reqwest::Client::new() }
    }

    pub async fn installed(&self) -> anyhow::Result<Vec<String>> {
        let t: Tags = self
            .http
            .get(format!("{}/api/tags", self.base))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(t.models.into_iter().map(|m| m.name).collect())
    }

    /// Streams assistant text pieces. Ollama sends one JSON object per line,
    /// and a line can be split across network chunks, so buffer until a newline.
    pub async fn chat_stream(
        &self,
        model: &str,
        messages: &[ChatMsg],
    ) -> anyhow::Result<impl Stream<Item = anyhow::Result<String>>> {
        let resp = self
            .http
            .post(format!("{}/api/chat", self.base))
            .json(&serde_json::json!({ "model": model, "messages": messages, "stream": true }))
            .send()
            .await?
            .error_for_status()?;
        let mut bytes = resp.bytes_stream();
        Ok(async_stream::try_stream! {
            let mut buf: Vec<u8> = Vec::new();
            while let Some(chunk) = bytes.next().await {
                buf.extend_from_slice(&chunk?);
                while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = buf.drain(..=pos).collect();
                    let line = &line[..line.len() - 1];
                    if line.is_empty() { continue; }
                    let c: ChatChunk = serde_json::from_slice(line)?;
                    if let Some(m) = c.message {
                        if !m.content.is_empty() { yield m.content; }
                    }
                    if c.done { return; }
                }
            }
        })
    }

    /// Downloads a model, calling `progress` with a status line as Ollama reports it.
    pub async fn pull(&self, name: &str, mut progress: impl FnMut(&str)) -> anyhow::Result<()> {
        let resp = self
            .http
            .post(format!("{}/api/pull", self.base))
            .json(&serde_json::json!({ "model": name, "stream": true }))
            .send()
            .await?
            .error_for_status()?;
        let mut bytes = resp.bytes_stream();
        let mut buf: Vec<u8> = Vec::new();
        while let Some(chunk) = bytes.next().await {
            buf.extend_from_slice(&chunk?);
            while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buf.drain(..=pos).collect();
                let v: serde_json::Value = serde_json::from_slice(&line[..line.len() - 1])?;
                if let Some(e) = v.get("error").and_then(|e| e.as_str()) {
                    anyhow::bail!("{e}");
                }
                if let Some(st) = v.get("status").and_then(|s| s.as_str()) {
                    progress(st);
                }
            }
        }
        Ok(())
    }

    pub async fn delete(&self, name: &str) -> anyhow::Result<()> {
        self.http
            .delete(format!("{}/api/delete", self.base))
            .json(&serde_json::json!({ "model": name }))
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }
}
