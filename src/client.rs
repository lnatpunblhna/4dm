use serde_json::{Value, json};
use std::io::{self, Read, Write};

#[derive(Clone, Default)]
pub struct Client {
    pub addr: String,
    pub token: String,
}
const MAX: usize = 12 * 1024 * 1024;
impl Client {
    fn request(&self, mut req: Value) -> io::Result<Value> {
        req["token"] = json!(self.token);
        let bytes = serde_json::to_vec(&req)?;
        if bytes.len() > MAX {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut stream = crate::room::handshake(&self.addr, 3)?;
        stream.set_read_timeout(Some(std::time::Duration::from_secs(12)))?;
        stream.write_all(&(bytes.len() as u32).to_be_bytes())?;
        stream.write_all(&bytes)?;
        let mut header = [0; 4];
        stream.read_exact(&mut header)?;
        let size = u32::from_be_bytes(header) as usize;
        if size == 0 || size > MAX {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut data = vec![0; size];
        stream.read_exact(&mut data)?;
        Ok(serde_json::from_slice(&data)?)
    }
    pub fn rpc(&self, req: Value) -> Result<Value, String> {
        let reply = self.request(req).map_err(|e| match e.kind() {
            io::ErrorKind::InvalidInput => "请使用 IP:端口 或 域名:端口 格式".to_owned(),
            io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => {
                "服务端版本不兼容，请使用 Echo 0.7".to_owned()
            }
            _ => format!("连接失败，请检查服务端与网络 ({})", e.kind()),
        })?;
        if let Some(err) = reply["error"].as_str() {
            return Err(err.to_string());
        }
        Ok(reply)
    }
}
