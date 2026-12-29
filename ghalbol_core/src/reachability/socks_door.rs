//! The server side of SOCKS 5, as far as two programs on this device need it: the app itself, to get
//! into Tor ([`super::tor`]), and Tor, to get into a disguised entrance ([`super::entrances`]).

use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const NO_AUTH: u8 = 0;
const USER_AND_PASSWORD: u8 = 2;
const CONNECT: u8 = 1;

pub(super) struct Asked {
    pub user: Vec<u8>,
    pub password: Vec<u8>,
    pub host: String,
    pub port: u16,
    tcp: TcpStream,
}

/// A door that only this device can reach.
pub(super) async fn open() -> io::Result<(TcpListener, SocketAddr)> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let addr = listener.local_addr()?;
    Ok((listener, addr))
}

fn refuse(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

/// Read what the caller wants, up to the point where it waits for the answer.
pub(super) async fn hear(mut tcp: TcpStream) -> io::Result<Asked> {
    let _ = tcp.set_nodelay(true);
    if tcp.read_u8().await? != 5 {
        return Err(refuse("not SOCKS 5"));
    }
    let methods = short(&mut tcp).await?;
    let (mut user, mut password) = (Vec::new(), Vec::new());
    if methods.contains(&USER_AND_PASSWORD) {
        tcp.write_all(&[5, USER_AND_PASSWORD]).await?;
        if tcp.read_u8().await? != 1 {
            return Err(refuse("unknown sign-in"));
        }
        user = short(&mut tcp).await?;
        password = short(&mut tcp).await?;
        tcp.write_all(&[1, 0]).await?;
    } else if methods.contains(&NO_AUTH) {
        tcp.write_all(&[5, NO_AUTH]).await?;
    } else {
        tcp.write_all(&[5, 0xff]).await?;
        return Err(refuse("no common sign-in"));
    }
    let mut head = [0u8; 4];
    tcp.read_exact(&mut head).await?;
    if head[0] != 5 || head[1] != CONNECT {
        return Err(refuse("only CONNECT"));
    }
    let host = match head[3] {
        1 => Ipv4Addr::from(tcp.read_u32().await?).to_string(),
        3 => String::from_utf8(short(&mut tcp).await?).map_err(|_| refuse("host name"))?,
        4 => Ipv6Addr::from(tcp.read_u128().await?).to_string(),
        _ => return Err(refuse("unknown address")),
    };
    let port = tcp.read_u16().await?;
    Ok(Asked { user, password, host, port, tcp })
}

async fn short(tcp: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut out = vec![0; usize::from(tcp.read_u8().await?)];
    tcp.read_exact(&mut out).await?;
    Ok(out)
}

impl Asked {
    /// The way is open: from here on the connection carries the caller's own bytes.
    pub async fn accept(mut self) -> io::Result<TcpStream> {
        self.answer(0).await?;
        Ok(self.tcp)
    }

    pub async fn reject(mut self) {
        let _ = self.answer(1).await;
    }

    async fn answer(&mut self, code: u8) -> io::Result<()> {
        self.tcp.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_socks::tcp::socks5::Socks5Stream;

    #[tokio::test]
    async fn a_name_and_a_password_come_through() {
        let (door, addr) = open().await.unwrap();
        let server = tokio::spawn(async move {
            let asked = hear(door.accept().await.unwrap().0).await.unwrap();
            assert_eq!((asked.user.as_slice(), asked.password.as_slice()), (&b"me"[..], &b"secret"[..]));
            assert_eq!((asked.host.as_str(), asked.port), ("coord.example.org", 443));
            asked.accept().await.unwrap().write_all(b"hello").await.unwrap();
            let asked = hear(door.accept().await.unwrap().0).await.unwrap();
            assert!(asked.user.is_empty());
            assert_eq!(asked.host, "203.0.113.7");
            asked.reject().await;
        });
        let mut there = Socks5Stream::connect_with_password(addr, "coord.example.org:443", "me", "secret")
            .await
            .unwrap();
        let mut got = [0u8; 5];
        there.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"hello");
        assert!(Socks5Stream::connect(addr, "203.0.113.7:1").await.is_err());
        server.await.unwrap();
    }
}
