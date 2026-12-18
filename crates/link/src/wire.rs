//! Length-prefixed JSON messages (`u32` big-endian length, then JSON).

use serde::{Serialize, de::DeserializeOwned};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::LinkError;

const MAX_MESSAGE: usize = 64 * 1024;

pub async fn write_message<W: AsyncWrite + Unpin>(
    writer: &mut W,
    message: &impl Serialize,
) -> Result<(), LinkError> {
    let body = serde_json::to_vec(message).map_err(|e| LinkError::Protocol(e.to_string()))?;
    if body.len() > MAX_MESSAGE {
        return Err(LinkError::Protocol("message too large".into()));
    }
    let mut frame = Vec::with_capacity(4 + body.len());
    frame.extend_from_slice(&(body.len() as u32).to_be_bytes());
    frame.extend_from_slice(&body);
    writer
        .write_all(&frame)
        .await
        .map_err(|e| LinkError::Connection(e.to_string()))?;
    writer
        .flush()
        .await
        .map_err(|e| LinkError::Connection(e.to_string()))
}

pub async fn read_message<R: AsyncRead + Unpin, T: DeserializeOwned>(
    reader: &mut R,
) -> Result<T, LinkError> {
    let mut len = [0u8; 4];
    reader
        .read_exact(&mut len)
        .await
        .map_err(|e| LinkError::Connection(e.to_string()))?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_MESSAGE {
        return Err(LinkError::Protocol("message too large".into()));
    }
    let mut body = vec![0u8; len];
    reader
        .read_exact(&mut body)
        .await
        .map_err(|e| LinkError::Connection(e.to_string()))?;
    serde_json::from_slice(&body).map_err(|e| LinkError::Protocol(e.to_string()))
}
